//! Multi-step dialog with a shared navigation footer.
//!
//! The default horizontal layout fades the landscape into the page. Use
//! `set_sidebar_style(AssistantSidebarStyle::Divider)` for a hard edge or
//! `set_layout(AssistantLayout::Banner)` for a panoramic step header.
//! Set the task title on the window. Each page can have a short step title,
//! a longer heading, and its own side and header images.

mod appearance;

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::header_bar::{HeaderBar, HeaderBarChildId};
use crate::identity::OwnerId;
use crate::image::ImagePixels;
use crate::notebook::{Notebook, NotebookPageId, NotebookTabLabel};
use crate::signal::{HandlerId, Signal};
use crate::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry, SizeGroupWidgetId};
use crate::widget::{Button, Label, WidgetChange, WidgetError, WidgetEventKind, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChangeKind, WidgetBoxChildId};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const DEFAULT_ASSISTANT_PAGE_PADDING: u32 = 17;
pub(crate) const MAX_ASSISTANT_PAGE_PADDING: u32 = i16::MAX as u32;
/// Horizontal places the step list beside the page. Banner stacks the artwork above it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AssistantLayout { #[default] Horizontal, Banner }

/// Treatment of the boundary between the step list and the page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AssistantSidebarStyle { #[default] Fade, Divider }

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Dialog, kind, msg)
}
fn chrome(e: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("assistant: chrome: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AssistantPageId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssistantPageType { Intro, Content, Confirm, Summary, Progress, Custom }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssistantAction { Back, Forward, Apply, Close, Cancel, Last }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssistantEventKind { Apply, Cancel, Close, Prepare }

#[derive(Clone)]
pub struct AssistantEvent { pub kind: AssistantEventKind, pub page: Option<OwnedWidget>, pub id: Option<AssistantPageId> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssistantPageProperty { Type, Title, Heading, Complete, HasPadding, HeaderImage, SideImage }

#[derive(Clone)]
pub struct AssistantPageNotification { pub page: OwnedWidget, pub id: AssistantPageId, pub property: AssistantPageProperty }

#[derive(Clone, Copy, Debug)]
pub struct AssistantOptions { pub use_header_bar: Option<bool>, pub page_padding: u32 }
impl Default for AssistantOptions {
    fn default() -> Self { Self { use_header_bar: None, page_padding: DEFAULT_ASSISTANT_PAGE_PADDING } }
}

#[derive(Clone)]
struct Page {
    id: AssistantPageId,
    page: OwnedWidget,
    page_type: AssistantPageType,
    title: Option<Rc<str>>,
    complete: bool,
    complete_set: bool,
    has_padding: bool,
    header_image: Option<Arc<ImagePixels>>,
    side_image: Option<Arc<ImagePixels>>,
    wrapper: WidgetBox,
    page_slot: WidgetBoxChildId,
    wrapper_handler: HandlerId,
    source_handler: HandlerId,
    notebook_id: Option<NotebookPageId>,
    heading: Option<String>,
    step: appearance::Step,
    sidebar_id: WidgetBoxChildId,
}

impl Page {
    fn disconnect(&self) {
        self.page.widget_state().disconnect_changed(self.source_handler);
        self.wrapper.disconnect_changed(self.wrapper_handler);
    }
}

#[derive(Clone)]
enum ActionAdmission { Box(WidgetBoxChildId), Header(HeaderBarChildId) }

#[derive(Clone)]
struct ActionWidget { object: OwnedWidget, admission: ActionAdmission, button_member: Option<SizeGroupWidgetId> }

pub(crate) type AssistantForwardFunction = Rc<dyn Fn(&Assistant, i32) -> i32>;

#[derive(Default)]
struct AssistantState {
    sequence: u64,
    pages: Vec<Page>,
    current: Option<AssistantPageId>,
    visited: Vec<AssistantPageId>,
    committed: bool,
    actions: Vec<ActionWidget>,
}

impl AssistantState {
    fn index(&self, id: AssistantPageId) -> Result<usize, ToolkitError> {
        self.pages.iter().position(|p| p.id == id).ok_or_else(|| err(ErrorKind::InvalidArgument, "assistant: invalid page"))
    }
    fn page(&self, id: AssistantPageId) -> Result<&Page, ToolkitError> { Ok(&self.pages[self.index(id)?]) }
    fn current_page(&self) -> Option<&Page> { self.pages.iter().find(|p| Some(p.id) == self.current) }
}

#[doc(hidden)]
pub struct AssistantInner {
    owner: OwnerId,
    window: Window,
    content: Notebook,
    sidebar: WidgetBox,
    middle: WidgetBox,
    heading_box: WidgetBox,
    heading: Label,
    counter: Label,
    layout: Cell<AssistantLayout>,
    sidebar_style: Cell<AssistantSidebarStyle>,
    artwork: appearance::Artwork,
    button_group: SizeGroup,
    action_area: WidgetBox,
    header: Option<HeaderBar>,
    buttons: Vec<(AssistantAction, Button)>,
    options: AssistantOptions,
    state: RefCell<AssistantState>,
    forward: RefCell<Option<AssistantForwardFunction>>,
    event: Signal<AssistantEvent>,
    page_notify: Signal<AssistantPageNotification>,
    buttons_busy: Cell<bool>,
    titles_busy: Cell<bool>,
    source_error: RefCell<Option<ToolkitError>>,
    base_handler: Cell<Option<HandlerId>>,
}

impl Drop for AssistantInner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.window.widget().disconnect_changed(h); }
        self.window.set_subclass_map_step(None);
        for p in &self.state.get_mut().pages { p.disconnect(); }
    }
}

#[derive(Clone)]
pub struct Assistant(Rc<AssistantInner>);
crate::impl_rc_handle!(Assistant => AssistantInner);
pub type WeakAssistant = crate::handle::WeakHandle<Assistant>;

impl WidgetObject for Assistant {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.window.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.window.forall_children() }
}

struct BusyGuard<'a>(&'a Cell<bool>);
impl<'a> BusyGuard<'a> {
    fn enter(flag: &'a Cell<bool>) -> Option<Self> { (!flag.replace(true)).then(|| Self(flag)) }
}
impl Drop for BusyGuard<'_> { fn drop(&mut self) { self.0.set(false); } }

impl Assistant {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_environment(AssistantOptions::default(), None, None) }

    pub fn with_environment(
        options: AssistantOptions,
        environment: Option<&crate::window_group::WindowEnvironment>,
        settings: Option<&crate::settings::Settings>,
    ) -> Result<Self, ToolkitError> {
        if options.page_padding > MAX_ASSISTANT_PAGE_PADDING {
            return Err(err(ErrorKind::Overflow, "assistant: capacity"));
        }
        let window = match environment { Some(e) => Window::with_environment(e)?, None => Window::new() };
        let settings = match settings {
            Some(s) => Some(s.clone()),
            None => window.get_screen().map(|s| s.get_settings().map_err(chrome)).transpose()?,
        };
        if let Some(s) = &settings { window.widget().set_settings(Some(s.clone()))?; }
        let use_header_bar = match (options.use_header_bar, &settings) {
            (Some(v), _) => v,
            (None, Some(s)) => matches!(s.get("gtk-dialogs-use-header").map_err(chrome)?, crate::settings::SettingValue::Boolean(true)),
            (None, None) => false,
        };
        window.widget().set_constructed_type("GtkAssistant", "assistant");
        window.request_initial_hints(Some(crate::gdk_window::GdkWindowTypeHint::Dialog), Some(true));
        window.set_default_size(610, 400);
        let (root, middle) = (WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Horizontal, 0));
        let content = Notebook::new();
        content.set_show_tabs(false)?;
        content.set_show_border(false)?;
        // A tabless Notebook supplies page management. Leave the continuous window
        // surface visible under the page, including the fading edge of the artwork.
        content.widget().connect_draw(|e| {
            crate::container::draw_container_children(e).is_ok()
        })?;
        let sidebar = WidgetBox::new(BoxOrientation::Vertical, 0);
        sidebar.widget().set_no_show_all(true)?;
        sidebar.widget().set_size_request(184, -1);
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let heading_box = WidgetBox::new(BoxOrientation::Vertical, 2);
        let counter = Label::new("");
        let heading = Label::new("");
        for label in [&counter, &heading] {
            label.set_xalign(0.);
            label.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
            label.widget().set_no_show_all(true)?;
            label.widget().set_margin_start(18);
            label.widget().set_margin_end(18);
            heading_box.pack_start(OwnedWidget::new(label.clone()), false, true, 0)?;
        }
        heading.set_line_wrap(true)?;
        heading.widget().set_margin_top(18);
        counter.widget().set_margin_top(14);
        column.pack_start(OwnedWidget::new(heading_box.clone()), false, true, 0)?;
        column.pack_start(OwnedWidget::new(content.clone()), false, true, 0)?;
        middle.pack_start(OwnedWidget::new(sidebar.clone()), false, true, 0)?;
        middle.pack_start(OwnedWidget::new(column.clone()), true, true, 0)?;
        root.pack_start(OwnedWidget::new(middle.clone()), true, true, 0)?;
        let rule = crate::separator::Separator::new(BoxOrientation::Horizontal);
        rule.widget().get_style_context()?.add_class("assistant-footer")?;
        root.pack_start(OwnedWidget::new(rule.clone()), false, true, 0)?;
        let button_group = SizeGroupRegistry::new().create_group(SizeGroupMode::Horizontal).map_err(chrome)?;
        let action_area = WidgetBox::new(BoxOrientation::Horizontal, 8);
        action_area.widget().set_margins(WidgetMargins { left: 16, right: 16, top: 12, bottom: 12 });
        action_area.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        root.pack_end(OwnedWidget::new(action_area.clone()), false, true, 0)?;
        window.set_child(Some(&OwnedWidget::new(root.clone())))?;
        // Explicit header actions are for application-provided widgets only.
        let header = window.install_base_header_bar(None, true)?;
        let header = use_header_bar.then_some(header);
        let translations = crate::localization::TranslationContext::new();
        let mut buttons = Vec::new();
        for (action, text) in [
            (AssistantAction::Cancel, "_Cancel"), (AssistantAction::Close, "_Close"),
            (AssistantAction::Apply, "_Finish"), (AssistantAction::Last, "_Finish"),
            (AssistantAction::Forward, "_Next"), (AssistantAction::Back, "_Back"),
        ] {
            let label = translations.translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), text)
                .unwrap_or_else(|_| text.to_owned());
            let btn = Button::new_with_mnemonic(&label);
            btn.widget().set_can_default(true)?;
            btn.widget().set_no_show_all(true)?;
            btn.widget().set_visible(matches!(action, AssistantAction::Back | AssistantAction::Forward | AssistantAction::Cancel))?;
            btn.widget().set_size_request(90, 34);
            if action == AssistantAction::Cancel {
                btn.widget().set_margin_start(12);
            } else {
                button_group.add_widget(btn.widget()).map_err(chrome)?;
            }
            if matches!(action, AssistantAction::Forward | AssistantAction::Apply) {
                btn.widget().get_style_context()?.add_class("assistant-next")?;
            }
            action_area.pack_end(OwnedWidget::new(btn.clone()), false, true, 0)?;
            buttons.push((action, btn));
        }
        for w in [root.widget(), middle.widget(), column.widget(), heading_box.widget(), content.widget(), rule.widget(), action_area.widget()] {
            w.set_visible(true)?;
        }
        let assistant = Self(Rc::new(AssistantInner {
            owner: OwnerId::new(), window, content, sidebar, middle, heading_box, heading, counter,
            layout: Cell::default(), sidebar_style: Cell::default(), artwork: Default::default(), button_group, action_area,
            header, buttons, options, state: RefCell::default(),
            forward: RefCell::new(None), event: Signal::new(), page_notify: Signal::new(),
            buttons_busy: Cell::new(false), titles_busy: Cell::new(false),
            source_error: RefCell::new(None), base_handler: Cell::new(None),
        }));
        appearance::install(&assistant)?;
        let weak = assistant.downgrade();
        assistant.widget().connect_specific_event(WidgetEventKind::KeyPress, move |e| {
            e.event.get_keyval() == Some(crate::keysym::keyval_from_name("Escape"))
                && weak.upgrade().is_some_and(|a| a.escape().unwrap_or(false))
        })?;
        for &(action, ref btn) in &assistant.0.buttons {
            let w = assistant.downgrade();
            btn.connect_clicked(move |_| { if let Some(a) = w.upgrade() { a.retain(a.activate_action(action)); } })?;
        }
        let w = assistant.downgrade();
        let h = assistant.widget().connect_changed(move |c| {
            let Some(a) = w.upgrade() else { return; };
            match c {
                WidgetChange::Destroyed => { a.retire_pages(); a.0.event.disconnect_all(); }
                WidgetChange::Visible(_) if a.widget().is_visible() => a.retain(a.mapping_changed(true)),
                _ => {}
            }
        })?;
        assistant.0.base_handler.set(Some(h));
        let w = assistant.downgrade();
        assistant.0.window.set_subclass_map_step(Some(Rc::new(move |_, mapped| {
            if let Some(a) = w.upgrade() { a.retain(a.mapping_changed(mapped)); }
        })));
        Ok(assistant)
    }

    // Only the active page can claim spare vertical space. Keep the stack
    // outside its padding and let short pages end at their natural height.
    fn update_page_layout(&self) -> Result<(), ToolkitError> {
        let (padding, page) = {
            let s = self.0.state.borrow();
            let Some(p) = s.current_page() else { return Ok(()); };
            (p.has_padding, p.page.widget_state())
        };
        let p = if padding { self.0.options.page_padding as i16 } else { 0 };
        let content = self.0.content.widget();
        content.set_margins(WidgetMargins { left: p, right: p, top: p, bottom: p });
        let expand = page.compute_expand(WidgetLayoutAxis::Vertical)?;
        content.set_expand(WidgetLayoutAxis::Vertical, expand)?;
        Ok(())
    }

    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn widget(&self) -> WidgetState { self.0.window.widget() }
    pub fn downgrade(&self) -> WeakAssistant { crate::handle::RcHandle::downgrade(self) }
    pub fn use_header_bar(&self) -> bool { self.0.header.is_some() }
    pub fn content(&self) -> Notebook { self.0.content.clone() }
    pub fn layout(&self) -> AssistantLayout { self.0.layout.get() }
    pub fn set_layout(&self, layout: AssistantLayout) -> Result<(), ToolkitError> {
        if self.0.layout.replace(layout) == layout { return Ok(()); }
        let banner = layout == AssistantLayout::Banner;
        self.0.heading_box.widget().set_size_request(-1, if banner { 132 } else { -1 });
        self.0.heading.widget().set_margin_top(if banner { 0 } else { 18 });
        self.0.heading.widget().set_margin_bottom(if banner { 18 } else { 0 });
        self.update_title_state()?;
        self.0.middle.widget().queue_draw()
    }

    pub fn sidebar_style(&self) -> AssistantSidebarStyle { self.0.sidebar_style.get() }
    pub fn set_sidebar_style(&self, style: AssistantSidebarStyle) -> Result<(), ToolkitError> {
        if self.0.sidebar_style.replace(style) != style && self.layout() == AssistantLayout::Horizontal {
            self.invalidate_sidebar(true)?;
        }
        Ok(())
    }

    pub fn n_pages(&self) -> usize { self.0.state.borrow().pages.len() }

    pub fn current_page(&self) -> i32 {
        let s = self.0.state.borrow();
        s.pages.iter().position(|p| Some(p.id) == s.current).map_or(-1, |i| i as i32)
    }

    pub fn nth_page(&self, index: i32) -> Option<OwnedWidget> {
        let s = self.0.state.borrow();
        let idx = if index == -1 { s.pages.len().checked_sub(1)? } else { usize::try_from(index).ok()? };
        s.pages.get(idx).map(|p| p.page.clone())
    }

    pub fn append_page(&self, page: &OwnedWidget) -> Result<AssistantPageId, ToolkitError> { self.insert_page(page, -1) }
    pub fn prepend_page(&self, page: &OwnedWidget) -> Result<AssistantPageId, ToolkitError> { self.insert_page(page, 0) }

    /// Take the last error from a draw or event callback.
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.source_error.take() }

    fn retain(&self, res: Result<(), ToolkitError>) {
        if let Err(e) = res { self.0.source_error.replace(Some(e)); }
    }

    fn mapping_changed(&self, mapped: bool) -> Result<(), ToolkitError> {
        let first = {
            let s = self.0.state.borrow();
            if !mapped || s.current.is_some() { return Ok(()); }
            s.pages.iter().find(|p| p.page.widget_state().is_visible()).map(|p| p.id)
        };
        if let Some(id) = first { self.select(id, false)?; }
        Ok(())
    }

    fn update_title_state(&self) -> Result<(), ToolkitError> {
        let Some(_g) = BusyGuard::enter(&self.0.titles_busy) else { return Ok(()); };
        appearance::sync(self)
    }

    fn retire_pages(&self) {
        let pages = {
            let mut s = self.0.state.borrow_mut();
            s.current = None;
            s.visited.clear();
            std::mem::take(&mut s.pages)
        };
        for p in &pages { p.disconnect(); }
    }

    fn page_field<T>(&self, id: AssistantPageId, f: impl FnOnce(&Page) -> T) -> Result<T, ToolkitError> {
        Ok(f(self.0.state.borrow().page(id)?))
    }

    pub fn insert_page(&self, page: &OwnedWidget, position: i32) -> Result<AssistantPageId, ToolkitError> {
        let widget = page.widget_state();
        widget.ensure_live()?;
        if widget.is_toplevel() || widget.has_container_parent() {
            return Err(err(ErrorKind::InvalidArgument, "assistant: invalid page"));
        }
        let (id, index) = {
            let mut s = self.0.state.borrow_mut();
            s.sequence += 1;
            let idx = usize::try_from(position).ok().filter(|i| *i <= s.pages.len()).unwrap_or(s.pages.len());
            (AssistantPageId { owner: self.0.owner, sequence: s.sequence }, idx)
        };
        let step = appearance::Step::new()?;
        let sidebar_id = self.0.sidebar.pack_start(OwnedWidget::new(step.row.clone()), false, true, 0)?;
        self.0.sidebar.reorder_child(sidebar_id, index as i32)?;
        let wrapper = WidgetBox::new(BoxOrientation::Horizontal, 0);
        wrapper.widget().set_visible(true)?;
        let page_slot = wrapper.pack_start(page.clone(), true, true, 0)?;
        let w = self.downgrade();
        let source_handler = widget.connect_changed(move |c| {
            let Some(a) = w.upgrade() else { return; };
            match c {
                WidgetChange::Layout(change) if change.previous.vertical_expansion != change.current.vertical_expansion
                    && a.is_current(id) => a.retain(a.update_page_layout()),
                WidgetChange::Destroyed if a.page_is_observed(id) => a.retain(a.remove_page(id).map(drop)),
                WidgetChange::Visible(_) if a.page_is_observed(id) => a.retain(a.observe_page()),
                _ => {}
            }
        })?;
        let w = self.downgrade();
        let wrapper_handler = wrapper.connect_changed(move |c| {
            if c.kind == WidgetBoxChangeKind::Removed(page_slot) {
                if let Some(a) = w.upgrade().filter(|a| a.page_is_observed(id)) { a.retain(a.remove_page(id).map(drop)); }
            }
        });
        let record = Page {
            id, page: page.clone(), page_type: AssistantPageType::Content, title: None,
            complete: false, complete_set: false, has_padding: true, header_image: None,
            side_image: None, wrapper: wrapper.clone(), page_slot, wrapper_handler, source_handler,
            notebook_id: None, heading: None, step, sidebar_id,
        };
        self.0.state.borrow_mut().pages.insert(index, record);
        let nid = self.0.content.insert_page(&OwnedWidget::new(wrapper), NotebookTabLabel::Automatic, index as i32)?;
        if let Some(p) = self.0.state.borrow_mut().pages.iter_mut().find(|p| p.id == id) { p.notebook_id = Some(nid); }
        self.observe_page()?;
        Ok(id)
    }

    fn page_is_observed(&self, id: AssistantPageId) -> bool {
        !self.widget().is_destroyed() && self.0.state.borrow().index(id).is_ok()
    }

    pub fn remove_page(&self, id: AssistantPageId) -> Result<OwnedWidget, ToolkitError> {
        let page = self.0.state.borrow().page(id)?.clone();
        page.disconnect();
        if page.wrapper.snapshot().children.iter().any(|c| c.id == page.page_slot) {
            page.wrapper.remove(page.page_slot)?;
        }
        let mut self_loop = false;
        if self.0.state.borrow().current == Some(id) {
            let advanced = match self.next_page() {
                Ok(()) => { self_loop = self.0.state.borrow().current == Some(id); !self_loop }
                Err(ref e) if e.has_tag("assistant: flow broken") => false,
                Err(e) => return Err(e),
            };
            if !advanced {
                let mut s = self.0.state.borrow_mut();
                let idx = s.pages.iter().position(|p| p.page.widget_state().is_visible());
                s.current = idx.and_then(|i| s.pages.get(i + usize::from(s.pages[i].id == id)).map(|p| p.id));
            }
        }
        self.0.sidebar.remove(page.sidebar_id)?;
        {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            s.visited.retain(|e| *e != id);
            if s.current == Some(id) { s.current = None; }
            s.pages.remove(idx);
        }
        if let Some(nid) = page.notebook_id {
            if self.0.content.snapshot().pages.iter().any(|p| p.id == nid) { self.0.content.remove_page(nid)?; }
        }
        self.update_buttons_state()?;
        self.update_title_state()?;
        if self_loop { Err(err(ErrorKind::InvalidArgument, "assistant: flow broken")) } else { Ok(page.page) }
    }

    fn observe_page(&self) -> Result<(), ToolkitError> {
        if self.0.state.borrow().current.is_none() { return Ok(()); }
        self.update_buttons_state()?;
        self.update_title_state()
    }

    fn emit(&self, kind: AssistantEventKind) {
        self.0.event.emit(&AssistantEvent { kind, page: None, id: None });
    }

    fn is_current(&self, id: AssistantPageId) -> bool { self.0.state.borrow().current == Some(id) }

    fn select(&self, id: AssistantPageId, remember: bool) -> Result<(), ToolkitError> {
        let page = {
            let mut s = self.0.state.borrow_mut();
            let p = s.page(id)?.page.clone();
            if remember && let Some(old) = s.current { s.visited.push(old); }
            s.current = Some(id);
            p
        };
        self.0.event.emit(&AssistantEvent { kind: AssistantEventKind::Prepare, page: Some(page.clone()), id: Some(id) });
        if !self.is_current(id) { return Ok(()); }
        let (nid, idx) = {
            let s = self.0.state.borrow();
            let i = s.index(id)?;
            (s.pages[i].notebook_id, i)
        };
        self.update_title_state()?;
        match nid { Some(n) => self.0.content.set_current(n)?, None => self.0.content.set_current_page(idx as i32)? };
        // The parent column needs the new natural height, even when both pages are compact.
        self.0.content.widget().queue_resize_no_redraw()?;
        if !self.is_current(id) { return Ok(()); }
        self.update_buttons_state()?;
        if page.widget_state().child_focus(crate::widget::WidgetFocusDirection::TabForward)? || !self.is_current(id) {
            return Ok(());
        }
        for action in [AssistantAction::Apply, AssistantAction::Close, AssistantAction::Forward, AssistantAction::Back, AssistantAction::Cancel, AssistantAction::Last] {
            let btn = self.button(action);
            if btn.widget().is_visible() && btn.widget().is_sensitive() { btn.widget().grab_focus()?; break; }
        }
        Ok(())
    }

    pub fn set_current_page(&self, index: i32) -> Result<(), ToolkitError> {
        let id = {
            let s = self.0.state.borrow();
            let i = if index < 0 { s.pages.len().checked_sub(1) } else { Some(index as usize) };
            i.and_then(|i| s.pages.get(i)).map(|p| p.id).ok_or_else(|| err(ErrorKind::InvalidArgument, "assistant: invalid page"))?
        };
        if self.is_current(id) { return Ok(()); }
        self.select(id, true)
    }

    fn next_index(&self, current: i32) -> i32 {
        if let Some(cb) = self.0.forward.borrow().clone() { return cb(self, current); }
        let s = self.0.state.borrow();
        let first = usize::try_from(current.saturating_add(1)).unwrap_or(0);
        s.pages.iter().enumerate().skip(first).find(|(_, p)| p.page.widget_state().is_visible()).map_or(-1, |(i, _)| i as i32)
    }

    pub fn set_forward_page_func(&self, cb: Option<AssistantForwardFunction>) -> Result<(), ToolkitError> {
        drop(self.0.forward.replace(cb));
        self.update_buttons_state()
    }

    pub fn next_page(&self) -> Result<(), ToolkitError> {
        let next = self.next_index(self.current_page());
        let id = {
            let s = self.0.state.borrow();
            usize::try_from(next).ok().and_then(|i| s.pages.get(i)).map(|p| p.id)
                .ok_or_else(|| err(ErrorKind::InvalidArgument, "assistant: flow broken"))?
        };
        self.select(id, true)
    }

    pub fn previous_page(&self) -> Result<(), ToolkitError> {
        let id = {
            let mut s = self.0.state.borrow_mut();
            loop {
                let id = s.visited.pop().ok_or_else(|| err(ErrorKind::InvalidArgument, "assistant: flow broken"))?;
                if s.pages.iter().any(|p| p.id == id && p.page_type != AssistantPageType::Progress && p.page.widget_state().is_visible()) {
                    break id;
                }
            }
        };
        self.select(id, false)
    }

    pub fn commit(&self) -> Result<(), ToolkitError> {
        { let mut s = self.0.state.borrow_mut(); s.visited.clear(); s.committed = true; }
        self.update_buttons_state()
    }

    pub fn page_complete(&self, id: AssistantPageId) -> Result<bool, ToolkitError> { self.page_field(id, |p| p.complete) }
    pub fn page_type(&self, id: AssistantPageId) -> Result<AssistantPageType, ToolkitError> { self.page_field(id, |p| p.page_type) }
    pub fn page_title(&self, id: AssistantPageId) -> Result<Option<String>, ToolkitError> { self.page_field(id, |p| p.title.as_deref().map(str::to_owned)) }
    pub fn page_has_padding(&self, id: AssistantPageId) -> Result<bool, ToolkitError> { self.page_field(id, |p| p.has_padding) }
    pub fn page_header_image(&self, id: AssistantPageId) -> Result<Option<Arc<ImagePixels>>, ToolkitError> { self.page_field(id, |p| p.header_image.clone()) }
    pub fn page_side_image(&self, id: AssistantPageId) -> Result<Option<Arc<ImagePixels>>, ToolkitError> { self.page_field(id, |p| p.side_image.clone()) }

    fn notify_page(&self, id: AssistantPageId, page: OwnedWidget, property: AssistantPageProperty) {
        self.0.page_notify.emit(&AssistantPageNotification { page, id, property });
    }

    fn change_page(&self, id: AssistantPageId, prop: AssistantPageProperty, change: impl FnOnce(&mut Page) -> bool) -> Result<(), ToolkitError> {
        let page = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            if !change(&mut s.pages[idx]) { return Ok(()); }
            s.pages[idx].page.clone()
        };
        match prop {
            AssistantPageProperty::Title if self.0.state.borrow().current.is_some() => self.update_title_state()?,
            AssistantPageProperty::Heading if self.is_current(id) => self.update_title_state()?,
            AssistantPageProperty::Complete | AssistantPageProperty::Type
                if self.is_current(id) || self.0.forward.borrow().is_some() => self.update_buttons_state()?,
            _ => {}
        }
        self.notify_page(id, page, prop);
        Ok(())
    }

    pub fn set_page_complete(&self, id: AssistantPageId, complete: bool) -> Result<(), ToolkitError> {
        self.change_page(id, AssistantPageProperty::Complete, |p| {
            if p.complete == complete { return false; }
            p.complete = complete; p.complete_set = true; true
        })
    }

    pub fn set_page_type(&self, id: AssistantPageId, page_type: AssistantPageType) -> Result<(), ToolkitError> {
        let before = self.page_complete(id)?;
        self.change_page(id, AssistantPageProperty::Type, |p| {
            if p.page_type == page_type { return false; }
            p.page_type = page_type;
            if page_type == AssistantPageType::Summary && !p.complete_set { p.complete = true; }
            true
        })?;
        let (complete, page) = self.page_field(id, |p| (p.complete, p.page.clone()))?;
        if before != complete { self.notify_page(id, page, AssistantPageProperty::Complete); }
        Ok(())
    }

    pub fn set_page_title(&self, id: AssistantPageId, title: Option<&str>) -> Result<(), ToolkitError> {
        if title.is_some_and(|t| t.contains('\0')) { return Err(err(ErrorKind::InvalidText, "assistant: invalid text")); }
        self.change_page(id, AssistantPageProperty::Title, |p| {
            if p.title.as_deref() == title { return false; }
            p.title = title.map(Rc::from);
            true
        })
    }

    /// A longer heading for the page or banner. The short title stays in the step list.
    pub fn set_page_heading(&self, id: AssistantPageId, heading: Option<&str>) -> Result<(), ToolkitError> {
        if heading.is_some_and(|t| t.contains('\0')) { return Err(err(ErrorKind::InvalidText, "assistant: invalid text")); }
        self.change_page(id, AssistantPageProperty::Heading, |p| {
            if p.heading.as_deref() == heading { return false; }
            p.heading = heading.map(str::to_owned);
            true
        })
    }

    pub fn page_heading(&self, id: AssistantPageId) -> Result<Option<String>, ToolkitError> {
        self.page_field(id, |p| p.heading.clone())
    }

    pub fn set_page_has_padding(&self, id: AssistantPageId, has_padding: bool) -> Result<(), ToolkitError> {
        let page = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            let p = &mut s.pages[idx];
            if std::mem::replace(&mut p.has_padding, has_padding) == has_padding { return Ok(()); }
            p.page.clone()
        };
        if self.is_current(id) { self.update_page_layout()?; }
        self.notify_page(id, page, AssistantPageProperty::HasPadding);
        Ok(())
    }

    pub fn set_page_header_image(&self, id: AssistantPageId, img: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        self.set_page_image(id, img, true)
    }
    pub fn set_page_side_image(&self, id: AssistantPageId, img: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        self.set_page_image(id, img, false)
    }

    fn set_page_image(&self, id: AssistantPageId, img: Option<Arc<ImagePixels>>, header: bool) -> Result<(), ToolkitError> {
        let page = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            let p = &mut s.pages[idx];
            let slot = if header { &mut p.header_image } else { &mut p.side_image };
            if slot.as_ref().map(Arc::as_ptr) == img.as_ref().map(Arc::as_ptr) { return Ok(()); }
            *slot = img.clone();
            p.page.clone()
        };
        if self.is_current(id) && header == (self.layout() == AssistantLayout::Banner) {
            self.set_artwork(img)?;
        }
        self.notify_page(id, page, if header { AssistantPageProperty::HeaderImage } else { AssistantPageProperty::SideImage });
        Ok(())
    }

    fn is_button_object(&self, obj: &OwnedWidget) -> bool {
        obj.widget_state().style_class().is_a(&self.button(AssistantAction::Cancel).widget().style_class())
    }

    pub fn add_action_widget(&self, obj: &OwnedWidget) -> Result<(), ToolkitError> {
        let w = obj.widget_state();
        w.ensure_live()?;
        if w.is_toplevel() || w.has_container_parent() { return Err(err(ErrorKind::InvalidArgument, "assistant: invalid page")); }
        let admission = if let Some(h) = &self.0.header {
            ActionAdmission::Header(h.pack_start(obj).map_err(chrome)?)
        } else {
            w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Baseline);
            ActionAdmission::Box(self.0.action_area.pack_end(obj.clone(), false, false, 0)?)
        };
        let button_member = self.is_button_object(obj).then(|| self.0.button_group.add_widget(&w).map_err(chrome)).transpose()?;
        self.0.state.borrow_mut().actions.push(ActionWidget { object: obj.clone(), admission, button_member });
        Ok(())
    }

    pub fn remove_action_widget(&self, obj: &OwnedWidget) -> Result<OwnedWidget, ToolkitError> {
        let action = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.actions.iter().position(|a| a.object.widget_state().shares_state_with(&obj.widget_state()))
                .ok_or_else(|| err(ErrorKind::InvalidArgument, "assistant: invalid page"))?;
            s.actions.remove(idx)
        };
        if let Some(m) = action.button_member { self.0.button_group.remove_widget(m).map_err(chrome)?; }
        match (&action.admission, &self.0.header) {
            (ActionAdmission::Box(id), _) => self.0.action_area.remove(*id)?,
            (ActionAdmission::Header(id), Some(h)) => { h.remove(*id).map_err(chrome)?; }
            _ => {}
        }
        Ok(action.object)
    }

    pub fn button(&self, action: AssistantAction) -> Button {
        self.0.buttons.iter().find(|(a, _)| *a == action).expect("all assistant actions are constructed").1.clone()
    }

    fn apply_button_policy(&self, kind: AssistantPageType, complete: bool, committed: bool, has_history: bool) -> Result<(), ToolkitError> {
        use AssistantAction as A;
        use AssistantPageType as P;
        let primary = match kind {
            P::Custom => None,
            P::Summary => Some(A::Close),
            P::Confirm => Some(A::Apply),
            _ => {
                let next = self.next_index(self.current_page());
                if (0..self.n_pages() as i32).contains(&next) { Some(A::Forward) }
                else if kind == P::Progress { None }
                else { Some(A::Apply) }
            }
        };
        let navigation = !matches!(kind, P::Summary | P::Custom);
        let unlocked = kind != P::Progress || complete;
        for (action, button) in &self.0.buttons {
            let (visible, sensitive) = match action {
                A::Back => (navigation, has_history && unlocked),
                A::Cancel => (navigation && !committed, unlocked),
                _ => (Some(*action) == primary, complete),
            };
            button.widget().set_sensitive(sensitive)?;
            button.widget().set_visible(visible)?;
        }
        self.window().set_default_button(primary.map(|a| self.button(a)).as_ref())
    }

    pub fn update_buttons_state(&self) -> Result<(), ToolkitError> {
        let Some(_g) = BusyGuard::enter(&self.0.buttons_busy) else { return Ok(()); };
        let (page, committed, history) = {
            let s = self.0.state.borrow();
            (s.current_page().map(|p| (p.page_type,p.complete)), s.committed, !s.visited.is_empty())
        };
        match page { Some((kind, complete)) => self.apply_button_policy(kind, complete, committed, history), None => Ok(()) }
    }

    pub fn activate_action(&self, action: AssistantAction) -> Result<(), ToolkitError> {
        match action {
            AssistantAction::Back => self.previous_page(),
            AssistantAction::Forward => self.next_page(),
            AssistantAction::Cancel => { self.emit(AssistantEventKind::Cancel); Ok(()) }
            AssistantAction::Close => { self.emit(AssistantEventKind::Close); Ok(()) }
            AssistantAction::Apply => {
                self.emit(AssistantEventKind::Apply);
                match self.next_page() {
                    Err(ref e) if e.has_tag("assistant: flow broken") => { self.emit(AssistantEventKind::Close); Ok(()) }
                    r => r,
                }
            }
            AssistantAction::Last => loop {
                let adv = self.0.state.borrow().current_page().is_some_and(|p| p.page_type == AssistantPageType::Content && p.complete);
                if !adv { return Ok(()); }
                self.next_page()?;
            },
        }
    }

    pub fn escape(&self) -> Result<bool, ToolkitError> {
        for action in [AssistantAction::Cancel, AssistantAction::Close] {
            let button = self.button(action);
            if button.widget().is_visible() && button.widget().is_sensitive() {
                self.activate_action(action)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    crate::signal_methods! {
        pub connect connect_event(&AssistantEvent) => [0.event];
        pub disconnect disconnect_event => [0.event];
        pub connect connect_page_notify(&AssistantPageNotification) => [0.page_notify];
        pub disconnect disconnect_page_notify => [0.page_notify];
    }
}

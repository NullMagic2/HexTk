//! Multi-step wizard dialog owning pages, sidebar titles, flow callbacks, and action controls.

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::header_bar::{HeaderBar, HeaderBarChildId};
use crate::identity::OwnerId;
use crate::image::ImagePixels;
use crate::notebook::{Notebook, NotebookPageId, NotebookTabLabel};
use crate::signal::{HandlerId, Signal};
use crate::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry, SizeGroupWidgetId};
use crate::widget::{Button, Label, WidgetChange, WidgetError, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChangeKind, WidgetBoxChildId};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const DEFAULT_ASSISTANT_PAGE_PADDING: u32 = 12;
pub(crate) const MAX_ASSISTANT_PAGE_PADDING: u32 = i16::MAX as u32;
const ACTION_SPACING: i32 = 6;
const BASE_ACTIONS: i32 = 2;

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
pub enum AssistantPageProperty { Type, Title, Complete, HasPadding, HeaderImage, SideImage }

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
    title: Option<String>,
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
    title_label: Label,
    current_title_label: Label,
    title_members: [SizeGroupWidgetId; 2],
    sidebar_ids: [WidgetBoxChildId; 2],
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
    title_group: SizeGroup,
    button_group: SizeGroup,
    action_area: WidgetBox,
    header: Option<HeaderBar>,
    buttons: Vec<(AssistantAction, Button)>,
    options: AssistantOptions,
    use_header_bar: bool,
    state: RefCell<AssistantState>,
    forward: RefCell<Option<AssistantForwardFunction>>,
    event: Signal<AssistantEvent>,
    page_notify: Signal<AssistantPageNotification>,
    buttons_busy: Cell<bool>,
    titles_busy: Cell<bool>,
    actions_busy: Cell<bool>,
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
    fn enter(flag: &'a Cell<bool>) -> Option<Self> { (!flag.replace(true)).then_some(Self(flag)) }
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
        let (root, middle) = (WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Horizontal, 0));
        let content = Notebook::new();
        content.set_show_tabs(false)?;
        content.set_show_border(false)?;
        let sidebar = WidgetBox::new(BoxOrientation::Vertical, 0);
        sidebar.widget().get_style_context().map_err(chrome)?.add_class("sidebar").map_err(chrome)?;
        let groups = SizeGroupRegistry::new();
        let title_group = groups.create_group(SizeGroupMode::Horizontal).map_err(chrome)?;
        let button_group = groups.create_group(SizeGroupMode::Horizontal).map_err(chrome)?;
        let action_area = WidgetBox::new(BoxOrientation::Horizontal, ACTION_SPACING as i16);
        Self::set_box_margin(&action_area, ACTION_SPACING as u32)?;
        action_area.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        middle.pack_start(OwnedWidget::new(sidebar.clone()), false, true, 0)?;
        middle.pack_start(OwnedWidget::new(content.clone()), true, true, 0)?;
        root.pack_start(OwnedWidget::new(middle.clone()), true, true, 0)?;
        root.pack_end(OwnedWidget::new(action_area.clone()), false, true, 0)?;
        window.set_child(Some(&OwnedWidget::new(root.clone())))?;
        let header = if use_header_bar {
            let h = HeaderBar::new().map_err(chrome)?;
            h.set_show_close_button(false);
            window.set_titlebar(Some(&OwnedWidget::new(h.clone())))?;
            h.widget().set_visible(true)?;
            Some(h)
        } else { None };
        let translations = crate::localization::TranslationContext::new();
        let mut buttons = Vec::new();
        for (action, text) in [
            (AssistantAction::Cancel, "_Cancel"), (AssistantAction::Close, "_Close"),
            (AssistantAction::Apply, "_Apply"), (AssistantAction::Last, "_Finish"),
            (AssistantAction::Forward, "_Next"), (AssistantAction::Back, "_Back"),
        ] {
            let label = translations.translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), text)
                .unwrap_or_else(|_| text.to_owned());
            let btn = Button::new_with_mnemonic(&label);
            btn.widget().set_can_default(true)?;
            btn.widget().set_no_show_all(true)?;
            btn.widget().set_visible(matches!(action, AssistantAction::Back | AssistantAction::Forward | AssistantAction::Cancel))?;
            button_group.add_widget(&btn.widget()).map_err(chrome)?;
            let obj = OwnedWidget::new(btn.clone());
            match &header {
                Some(h) => { h.pack_end(&obj).map_err(chrome)?; }
                None => { action_area.pack_end(obj, false, true, 0)?; }
            }
            buttons.push((action, btn));
        }
        for w in [root.widget(), middle.widget(), content.widget(), sidebar.widget(), action_area.widget()] {
            w.set_visible(true)?;
        }
        let assistant = Self(Rc::new(AssistantInner {
            owner: OwnerId::new(), window, content, sidebar, title_group, button_group, action_area,
            header, buttons, options, use_header_bar, state: RefCell::default(),
            forward: RefCell::new(None), event: Signal::new(), page_notify: Signal::new(),
            buttons_busy: Cell::new(false), titles_busy: Cell::new(false), actions_busy: Cell::new(false),
            source_error: RefCell::new(None), base_handler: Cell::new(None),
        }));
        for &(action, ref btn) in &assistant.0.buttons {
            let w = assistant.downgrade();
            btn.connect_clicked(move |_| { if let Some(a) = w.upgrade() { a.retain(a.activate_action(action)); } })?;
        }
        let w = assistant.downgrade();
        let h = assistant.widget().connect_changed(move |c| {
            let Some(a) = w.upgrade() else { return; };
            if matches!(c, WidgetChange::Destroyed) { a.retire_pages(); a.0.event.disconnect_all(); }
            else { a.retain(a.update_buttons_state()); }
        })?;
        assistant.0.base_handler.set(Some(h));
        let w = assistant.downgrade();
        assistant.0.window.set_subclass_map_step(Some(Rc::new(move |_, mapped| {
            if let Some(a) = w.upgrade() { a.retain(a.mapping_changed(mapped)); }
        })));
        Ok(assistant)
    }

    fn set_box_margin(wrapper: &WidgetBox, padding: u32) -> Result<(), ToolkitError> {
        let p = i16::try_from(padding).map_err(|_| err(ErrorKind::Overflow, "assistant: capacity"))?;
        wrapper.widget().set_margins(WidgetMargins { left: p, right: p, top: p, bottom: p });
        Ok(())
    }

    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn widget(&self) -> WidgetState { self.0.window.widget() }
    pub fn downgrade(&self) -> WeakAssistant { crate::handle::RcHandle::downgrade(self) }
    pub fn use_header_bar(&self) -> bool { self.0.use_header_bar }
    pub fn content(&self) -> Notebook { self.0.content.clone() }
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

    fn retain(&self, res: Result<(), ToolkitError>) {
        if let Err(e) = res { drop(self.0.source_error.replace(Some(e))); }
    }

    fn mapping_changed(&self, mapped: bool) -> Result<(), ToolkitError> {
        if !mapped {
            let mut s = self.0.state.borrow_mut();
            s.current = None;
            s.visited.clear();
            return Ok(());
        }
        let first = {
            let s = self.0.state.borrow();
            (s.current.is_none()).then(|| s.pages.iter().find(|p| p.page.widget_state().is_visible()).map(|p| p.id)).flatten()
        };
        if let Some(id) = first { self.select(id, false)?; }
        self.update_buttons_state()?;
        self.update_actions_size()?;
        self.update_title_state()
    }

    fn update_title_state(&self) -> Result<(), ToolkitError> {
        let Some(_g) = BusyGuard::enter(&self.0.titles_busy) else { return Ok(()); };
        let (pages, current) = { let s = self.0.state.borrow(); (s.pages.clone(), s.current) };
        let mut any = false;
        for (i, p) in pages.iter().enumerate() {
            let title = p.title.as_deref().unwrap_or("");
            let sel = Some(p.id) == current;
            let mut vis = !title.is_empty() && p.page.widget_state().is_visible();
            if !sel && !title.is_empty() {
                if (i > 0 && pages[i - 1].title.as_deref() == Some(title))
                    || pages[i + 1..].iter().take_while(|n| n.title.as_deref() == Some(title)).any(|n| Some(n.id) == current)
                { vis = false; }
            }
            any |= vis;
            for (lbl, show) in [(&p.title_label, vis && !sel), (&p.current_title_label, vis && sel)] {
                if lbl.label() != title { lbl.set_text(title)?; }
                lbl.widget().set_visible(show)?;
            }
        }
        self.0.sidebar.widget().set_visible(any)?;
        Ok(())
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
        let (title_label, current_title_label) = (Label::new(""), Label::new(""));
        for l in [&title_label, &current_title_label] { l.widget().set_no_show_all(true)?; l.set_xalign(0.0); }
        title_label.widget().set_visible(true)?;
        current_title_label.widget().get_style_context().map_err(chrome)?.add_class("highlight").map_err(chrome)?;
        let title_members = [
            self.0.title_group.add_widget(&title_label.widget()).map_err(chrome)?,
            self.0.title_group.add_widget(&current_title_label.widget()).map_err(chrome)?,
        ];
        let mut sids_vec = Vec::with_capacity(2);
        for (off, l) in [&title_label, &current_title_label].into_iter().enumerate() {
            let c = self.0.sidebar.pack_start(OwnedWidget::new(l.clone()), false, false, 0)?;
            self.0.sidebar.reorder_child(c, (index * 2 + off) as i32)?;
            sids_vec.push(c);
        }
        let sids = [sids_vec[0], sids_vec[1]];
        let wrapper = WidgetBox::new(BoxOrientation::Horizontal, 0);
        wrapper.widget().set_visible(true)?;
        let page_slot = wrapper.pack_start(page.clone(), true, true, 0)?;
        Self::set_box_margin(&wrapper, self.0.options.page_padding)?;
        let w = self.downgrade();
        let source_handler = widget.connect_changed(move |c| {
            let Some(a) = w.upgrade().filter(|a| a.page_is_observed(id)) else { return; };
            let r = match c {
                WidgetChange::Destroyed => a.remove_page(id).map(drop),
                WidgetChange::Visible(_) => a.observe_page(id),
                _ => Ok(()),
            };
            a.retain(r);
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
            notebook_id: None, title_label, current_title_label, title_members, sidebar_ids: sids,
        };
        self.0.state.borrow_mut().pages.insert(index, record);
        let nid = self.0.content.insert_page(&OwnedWidget::new(wrapper), NotebookTabLabel::Automatic, index as i32)?;
        if let Some(p) = self.0.state.borrow_mut().pages.iter_mut().find(|p| p.id == id) { p.notebook_id = Some(nid); }
        if self.widget().get_mapped() { self.update_buttons_state()?; self.update_actions_size()?; }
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
        let members = self.0.title_group.members().map_err(chrome)?;
        for m in page.title_members.into_iter().filter(|m| members.contains(m)) {
            self.0.title_group.remove_widget(m).map_err(chrome)?;
        }
        for t in page.sidebar_ids {
            if self.0.sidebar.snapshot().children.iter().any(|c| c.id == t) { self.0.sidebar.remove(t)?; }
        }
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
        if self.widget().get_mapped() { self.update_buttons_state()?; self.update_actions_size()?; }
        if self_loop { Err(err(ErrorKind::InvalidArgument, "assistant: flow broken")) } else { Ok(page.page) }
    }

    fn observe_page(&self, id: AssistantPageId) -> Result<(), ToolkitError> {
        self.0.state.borrow().index(id)?;
        if self.widget().get_mapped() { self.update_buttons_state()?; self.update_title_state()?; }
        Ok(())
    }

    fn emit(&self, kind: AssistantEventKind, page: Option<&Page>) {
        self.0.event.emit(&AssistantEvent { kind, page: page.map(|p| p.page.clone()), id: page.map(|p| p.id) });
    }

    fn is_current(&self, id: AssistantPageId) -> bool { self.0.state.borrow().current == Some(id) }

    fn select(&self, id: AssistantPageId, remember: bool) -> Result<(), ToolkitError> {
        let page = {
            let mut s = self.0.state.borrow_mut();
            let p = s.page(id)?.clone();
            if remember { if let Some(old) = s.current { s.visited.push(old); } }
            s.current = Some(id);
            p
        };
        self.emit(AssistantEventKind::Prepare, Some(&page));
        if !self.is_current(id) { return Ok(()); }
        let (title, nid, idx) = {
            let s = self.0.state.borrow();
            let i = s.index(id)?;
            (s.pages[i].title.clone(), s.pages[i].notebook_id, i)
        };
        self.update_title_state()?;
        self.window().set_title(title.as_deref())?;
        match nid { Some(n) => self.0.content.set_current(n)?, None => self.0.content.set_current_page(idx as i32)? };
        if !self.is_current(id) { return Ok(()); }
        if self.widget().get_mapped() { self.update_buttons_state()?; }
        if page.page.widget_state().child_focus(crate::widget::WidgetFocusDirection::TabForward)? || !self.is_current(id) {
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
        self.select(id, self.widget().get_mapped())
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
    pub fn page_title(&self, id: AssistantPageId) -> Result<Option<String>, ToolkitError> { self.page_field(id, |p| p.title.clone()) }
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
        self.update_buttons_state()?;
        self.update_title_state()?;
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
        let title = title.map(str::to_owned);
        self.change_page(id, AssistantPageProperty::Title, |p| p.title != title && { p.title = title; true })
    }

    pub fn set_page_has_padding(&self, id: AssistantPageId, has_padding: bool) -> Result<(), ToolkitError> {
        let (wrapper, page) = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            let p = &mut s.pages[idx];
            if std::mem::replace(&mut p.has_padding, has_padding) == has_padding { return Ok(()); }
            (p.wrapper.clone(), p.page.clone())
        };
        Self::set_box_margin(&wrapper, if has_padding { self.0.options.page_padding } else { 0 })?;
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
        let (old, page) = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.index(id)?;
            let p = &mut s.pages[idx];
            let slot = if header { &mut p.header_image } else { &mut p.side_image };
            let same = match (&*slot, &img) { (None, None) => true, (Some(a), Some(b)) => Arc::ptr_eq(a, b), _ => false };
            if same { return Ok(()); }
            (std::mem::replace(slot, img), p.page.clone())
        };
        drop(old);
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
        if self.widget().get_mapped() { self.update_actions_size()?; }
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
        if self.widget().get_mapped() { self.update_actions_size()?; }
        Ok(action.object)
    }

    pub fn button(&self, action: AssistantAction) -> Button {
        self.0.buttons.iter().find(|(a, _)| *a == action).expect("all assistant actions are constructed").1.clone()
    }

    fn last_target_from(&self, mut index: i32) -> Option<AssistantPageId> {
        let page_at = |i: i32| {
            let s = self.0.state.borrow();
            usize::try_from(i).ok().and_then(|i| s.pages.get(i)).map(|p| (p.id, p.page_type, p.complete))
        };
        for step in 0..self.n_pages() {
            let (_, pt, complete) = page_at(index)?;
            if pt != AssistantPageType::Content || (step > 0 && !complete) { return None; }
            index = self.next_index(index);
            match page_at(index) {
                Some((id, AssistantPageType::Confirm | AssistantPageType::Summary, _)) => return (step > 0).then_some(id),
                None => return None,
                Some(_) => {}
            }
        }
        None
    }

    fn update_actions_size(&self) -> Result<(), ToolkitError> {
        let Some(_g) = BusyGuard::enter(&self.0.actions_busy) else { return Ok(()); };
        let (pages, actions) = {
            let s = self.0.state.borrow();
            if s.current.is_none() { return Ok(()); }
            (s.pages.iter().map(|p| p.page.widget_state()).collect::<Vec<_>>(), s.actions.clone())
        };
        let mut count = 0;
        for (i, p) in pages.iter().enumerate() {
            if !p.is_visible() { continue; }
            let n = BASE_ACTIONS + i32::from(i > 0) + i32::from(self.last_target_from(i as i32).is_some());
            count = count.max(n);
        }
        count += actions.iter().filter(|a| self.is_button_object(&a.object)).count() as i32;
        let bw = self.button(AssistantAction::Cancel).widget().allocation().width;
        self.0.action_area.widget().set_size_request(count * bw + (count - 1) * ACTION_SPACING, -1);
        Ok(())
    }

    fn apply_button_policy(&self, page: &Page, committed: bool, has_history: bool) -> Result<(), ToolkitError> {
        use AssistantAction as A;
        use AssistantPageType as P;
        let sensitive: &[A] = match page.page_type {
            P::Intro => &[A::Cancel, A::Forward],
            P::Content | P::Progress => &[A::Cancel, A::Back, A::Forward],
            P::Confirm => &[A::Cancel, A::Back, A::Apply],
            P::Summary => &[A::Close],
            P::Custom => &[],
        };
        for &a in sensitive {
            let always = matches!(a, A::Cancel | A::Back) && page.page_type != P::Progress;
            self.button(a).widget().set_sensitive(always || page.complete)?;
        }
        let default = match page.page_type {
            P::Confirm => Some(A::Apply), P::Summary => Some(A::Close), P::Custom => None, _ => Some(A::Forward),
        };
        if let Some(d) = default { self.window().set_default_button(Some(&self.button(d)))?; }
        let (back, fwd, apply, close, last) = match page.page_type {
            P::Intro => (false, true, false, false, None),
            P::Content => (true, true, false, false, None),
            P::Confirm => (true, false, true, false, Some(false)),
            P::Summary => (false, false, false, true, Some(false)),
            P::Progress => {
                let n = self.next_index(self.current_page());
                (true, n >= 0 && (n as usize) < self.n_pages(), false, false, Some(false))
            }
            P::Custom => (false, false, false, false, Some(false)),
        };
        let last_vis = match last {
            Some(v) => v,
            None => {
                self.button(A::Last).widget().set_sensitive(page.complete)?;
                self.last_target_from(self.current_page()).is_some()
            }
        };
        let cancel = !committed && !matches!(page.page_type, P::Summary | P::Custom);
        for (a, vis) in [
            (A::Back, back && has_history), (A::Forward, fwd), (A::Apply, apply),
            (A::Close, close), (A::Last, last_vis), (A::Cancel, cancel),
        ] {
            self.button(a).widget().set_visible(vis)?;
        }
        Ok(())
    }

    pub fn update_buttons_state(&self) -> Result<(), ToolkitError> {
        let Some(_g) = BusyGuard::enter(&self.0.buttons_busy) else { return Ok(()); };
        let (page, committed, history) = {
            let s = self.0.state.borrow();
            (s.current_page().cloned(), s.committed, !s.visited.is_empty())
        };
        match page { Some(p) => self.apply_button_policy(&p, committed, history), None => Ok(()) }
    }

    pub fn activate_action(&self, action: AssistantAction) -> Result<(), ToolkitError> {
        match action {
            AssistantAction::Back => self.previous_page(),
            AssistantAction::Forward => self.next_page(),
            AssistantAction::Cancel => { self.emit(AssistantEventKind::Cancel, None); Ok(()) }
            AssistantAction::Close => { self.emit(AssistantEventKind::Close, None); Ok(()) }
            AssistantAction::Apply => {
                self.emit(AssistantEventKind::Apply, None);
                match self.next_page() {
                    Err(ref e) if e.has_tag("assistant: flow broken") => { self.emit(AssistantEventKind::Close, None); Ok(()) }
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
        let cancel = self.0.state.borrow().current_page().is_some_and(|p| p.page_type != AssistantPageType::Progress || p.complete);
        if cancel { self.emit(AssistantEventKind::Cancel, None); }
        Ok(true)
    }

    crate::signal_methods! {
        pub connect connect_event(&AssistantEvent) => [0.event];
        pub disconnect disconnect_event => [0.event];
        pub connect connect_page_notify(&AssistantPageNotification) => [0.page_notify];
        pub disconnect disconnect_page_notify => [0.page_notify];
    }
}

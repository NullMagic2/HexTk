//! Mount-request prompt dialogs and nonblocking user replies.

use crate::box_layout::BoxOrientation;
use crate::check_button::CheckButton;
use crate::dialog::{DialogOutcome, DialogWindow, ResponseFuture, ResponseId};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::GdkNativeScreen;
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, Label, WidgetChange};
use crate::widget_box::WidgetBox;
use crate::widget_object::OwnedWidget;
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

fn err_closed() -> ToolkitError { ToolkitError::new(ErrorDomain::Dialog, ErrorKind::Unavailable, "mount: display closed") }
fn err_busy() -> ToolkitError { ToolkitError::new(ErrorDomain::Dialog, ErrorKind::Busy, "mount: busy") }
fn err_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Dialog, ErrorKind::Stale, "mount: stale request") }
fn err_invalid() -> ToolkitError { ToolkitError::new(ErrorDomain::Dialog, ErrorKind::InvalidArgument, "mount: invalid value") }
fn service(error: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("mount: service: {:?}", error.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MountProperty { Parent, Screen, IsShowing }

#[derive(Clone)]
pub enum MountValue { Parent(Option<Window>), Screen(Option<GdkNativeScreen>), Boolean(bool) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MountPasswordFlags {
    pub username: bool,
    pub domain: bool,
    pub password: bool,
    pub anonymous: bool,
    pub saving: bool,
    pub encrypted_volume: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MountPasswordSave { #[default] Never, Session, Permanent }

#[derive(Clone)]
pub struct MountCredentials {
    pub username: Option<String>,
    pub domain: Option<String>,
    pub password: Option<String>,
    pub anonymous: bool,
    pub save: MountPasswordSave,
    pub hidden_volume: bool,
    pub system_volume: bool,
    pub pim: Option<u32>,
}

#[derive(Clone)]
pub enum MountReply { Password(MountCredentials), Choice(usize), Aborted }

struct ParentBinding { window: Window, handler: HandlerId, token: OwnerId }
impl Drop for ParentBinding {
    fn drop(&mut self) { self.window.widget().disconnect_changed(self.handler); }
}

#[derive(Clone)]
pub struct MountPasswordFields {
    pub username: Option<Entry>,
    pub domain: Option<Entry>,
    pub password: Option<Entry>,
    pub anonymous: Option<CheckButton>,
    pub save_session: Option<CheckButton>,
    pub save_permanent: Option<CheckButton>,
    pub hidden_volume: Option<CheckButton>,
    pub system_volume: Option<CheckButton>,
    pub pim: Option<Entry>,
}

impl MountPasswordFields {
    fn anonymous(&self) -> bool { self.anonymous.as_ref().is_some_and(CheckButton::is_active) }
    fn entries(&self) -> impl Iterator<Item = &Entry> {
        [&self.username, &self.domain, &self.password, &self.pim].into_iter().flatten()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MountProcess { pub pid: u32, pub name: String, pub command: Option<String> }

enum PromptKind {
    Password(MountPasswordFields),
    Question,
    Processes { host: WidgetBox, current: RefCell<Vec<MountProcess>> },
}

type Completion = Rc<RefCell<Option<Result<Rc<MountReply>, Rc<ToolkitError>>>>>;

struct PromptInner {
    token: OwnerId,
    dialog: DialogWindow,
    kind: PromptKind,
    choices: Vec<String>,
    screen: GdkNativeScreen,
    completion: Completion,
    completing: Cell<bool>,
}

#[derive(Clone)]
pub struct MountPrompt(Rc<PromptInner>);

impl MountPrompt {
    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn password_fields(&self) -> Option<MountPasswordFields> {
        match &self.0.kind { PromptKind::Password(f) => Some(f.clone()), _ => None }
    }
    pub fn choices(&self) -> &[String] { &self.0.choices }
    pub fn processes(&self) -> Vec<MountProcess> {
        match &self.0.kind { PromptKind::Processes { current, .. } => current.borrow().clone(), _ => Vec::new() }
    }
}

#[doc(hidden)]
pub struct Inner {
    parent: RefCell<Option<ParentBinding>>,
    screen: RefCell<Option<GdkNativeScreen>>,
    default_screen: GdkNativeScreen,
    active: RefCell<Option<MountPrompt>>,
    changed: Signal<MountProperty>,
    reply: Signal<Rc<MountReply>>,
    terminate: Signal<MountProcess>,
    error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(prompt) = self.active.get_mut().take() {
            *prompt.0.completion.borrow_mut() = Some(Ok(Rc::new(MountReply::Aborted)));
            prompt.0.dialog.window().widget().destroy();
        }
    }
}

#[derive(Clone)]
pub struct MountOperation(Rc<Inner>);

crate::impl_rc_handle!(MountOperation => Inner);
pub type WeakMountOperation = crate::handle::WeakHandle<MountOperation>;

impl MountOperation {
    pub fn new(parent: Option<&Window>, default_screen: &GdkNativeScreen) -> Result<Self, ToolkitError> {
        if default_screen.get_display().is_closed() { return Err(err_closed()); }
        let owner = Self(Rc::new(Inner {
            parent: RefCell::new(None),
            screen: RefCell::new(None),
            default_screen: default_screen.clone(),
            active: RefCell::new(None),
            changed: Signal::new(),
            reply: Signal::new(),
            terminate: Signal::new(),
            error: RefCell::new(None),
        }));
        owner.set_parent(parent)?;
        Ok(owner)
    }

    pub fn downgrade(&self) -> WeakMountOperation { crate::handle::RcHandle::downgrade(self) }
    fn notify(&self, property: MountProperty) { self.0.changed.emit(&property); }

    pub fn get_parent(&self) -> Option<Window> {
        self.0.parent.borrow().as_ref().map(|p| p.window.clone()).filter(|w| !w.widget().is_destroyed())
    }

    pub fn set_parent(&self, parent: Option<&Window>) -> Result<(), ToolkitError> {
        let same = match (self.get_parent(), parent) {
            (None, None) => true,
            (Some(old), Some(new)) => old.widget().shares_state_with(&new.widget()),
            _ => false,
        };
        if same { return Ok(()); }
        let binding = match parent {
            Some(p) => {
                let (token, weak) = (OwnerId::new(), self.downgrade());
                let handler = p.widget().connect_changed(move |change| {
                    if !matches!(change, WidgetChange::Destroyed) { return; }
                    let Some(owner) = weak.upgrade() else { return; };
                    let current = owner.0.parent.borrow().as_ref().is_some_and(|b| b.token == token);
                    if current { drop(owner.0.parent.borrow_mut().take()); }
                }).map_err(service)?;
                Some(ParentBinding { window: p.clone(), handler, token })
            }
            None => None,
        };
        drop(self.0.parent.replace(binding));
        if let Some(active) = self.active_prompt() {
            active.dialog().window().set_transient_for(parent).map_err(service)?;
        }
        self.notify(MountProperty::Parent);
        Ok(())
    }

    pub fn get_screen(&self) -> Result<GdkNativeScreen, ToolkitError> {
        let screen = if let Some(p) = self.active_prompt() {
            p.dialog().window().widget().bound_native_screen().map_err(service)?.unwrap_or_else(|| p.0.screen.clone())
        } else if let Some(parent) = self.get_parent() {
            parent.widget().bound_native_screen().map_err(service)?.unwrap_or_else(|| self.0.default_screen.clone())
        } else {
            self.0.screen.borrow().clone().unwrap_or_else(|| self.0.default_screen.clone())
        };
        if screen.get_display().is_closed() { Err(err_closed()) } else { Ok(screen) }
    }

    pub fn set_screen(&self, screen: &GdkNativeScreen) -> Result<(), ToolkitError> {
        if screen.get_display().is_closed() { return Err(err_closed()); }
        if self.0.screen.borrow().as_ref().is_some_and(|old| old.identity() == screen.identity()) {
            return Ok(());
        }
        self.0.screen.replace(Some(screen.clone()));
        let migration = match self.active_prompt() {
            Some(p) => p.dialog().window().widget().adopt_native_screen(screen)
                .map_err(|_| ToolkitError::new(ErrorDomain::Dialog, ErrorKind::Busy, "mount: active screen migration")),
            None => Ok(()),
        };
        self.notify(MountProperty::Screen);
        migration
    }

    pub fn is_showing(&self) -> bool { self.0.active.borrow().is_some() }
    pub fn active_prompt(&self) -> Option<MountPrompt> { self.0.active.borrow().clone() }
    fn current_prompt(&self, token: OwnerId) -> Option<MountPrompt> {
        self.active_prompt().filter(|p| p.0.token == token)
    }

    pub fn get_property(&self, property: MountProperty) -> MountValue {
        match property {
            MountProperty::Parent => MountValue::Parent(self.get_parent()),
            MountProperty::Screen => MountValue::Screen(self.0.screen.borrow().clone()),
            MountProperty::IsShowing => MountValue::Boolean(self.is_showing()),
        }
    }

    pub fn set_property(&self, property: MountProperty, value: MountValue) -> Result<(), ToolkitError> {
        match (property, value) {
            (MountProperty::Parent, MountValue::Parent(p)) => self.set_parent(p.as_ref()),
            (MountProperty::Screen, MountValue::Screen(Some(s))) => self.set_screen(&s),
            (MountProperty::IsShowing, _) => Err(ToolkitError::new(ErrorDomain::Dialog, ErrorKind::PermissionDenied, "mount: read only")),
            _ => Err(ToolkitError::new(ErrorDomain::Dialog, ErrorKind::InvalidProperty, "mount: wrong property")),
        }
    }

    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    fn retain_error(&self, res: Result<(), ToolkitError>) {
        if let Err(err) = res { self.0.error.replace(Some(err)); }
    }

    crate::signal_methods! {
        pub connect connect_changed(&MountProperty) => [0.changed];
        pub connect connect_reply(&Rc<MountReply>) => [0.reply];
        pub connect connect_terminate_process(&MountProcess) => [0.terminate];
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.changed.disconnect(id) || self.0.reply.disconnect(id) || self.0.terminate.disconnect(id)
    }

    fn prepare(&self, message: &str) -> Result<DialogWindow, ToolkitError> {
        if self.is_showing() { return Err(err_busy()); }
        let dialog = DialogWindow::new(Some(""), false).map_err(service)?;
        dialog.window().set_resizable(false);
        dialog.window().set_transient_for(self.get_parent().as_ref()).map_err(service)?;
        dialog.window().widget().adopt_native_screen(&self.get_screen()?).map_err(service)?;
        let (primary, secondary) = message.split_once('\n').map_or((message, None), |(p, s)| (p, Some(s)));
        for line in [Some(primary), secondary].into_iter().flatten() {
            pack(&dialog.get_content_area(), OwnedWidget::new(Label::new(line)))?;
        }
        Ok(dialog)
    }

    fn present(&self, dialog: DialogWindow, kind: PromptKind, choices: Vec<String>) -> Result<MountRequestFuture, ToolkitError> {
        if self.is_showing() { return Err(err_busy()); }
        let response = dialog.response_async(true).map_err(service)?;
        let token = OwnerId::new();
        let prompt = MountPrompt(Rc::new(PromptInner {
            token, dialog: dialog.clone(), kind, choices, screen: self.get_screen()?,
            completion: Rc::new(RefCell::new(None)), completing: Cell::new(false),
        }));
        let w1 = self.downgrade();
        dialog.connect_response(move |(_, r)| {
            if let Some(o) = w1.upgrade() { o.retain_error(o.complete(token, Some(*r), true)); }
        });
        let w2 = self.downgrade();
        dialog.window().widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(o) = w2.upgrade() { o.retain_error(o.complete(token, None, false)); }
            }
        }).map_err(service)?;
        self.0.active.replace(Some(prompt.clone()));
        let mut future = MountRequestFuture { owner: self.clone(), prompt, response, finished: false };
        if let Some(fields) = future.prompt.password_fields() {
            self.synchronize_password(&fields)?;
            self.bind_password_controls(token, &fields)?;
        }
        self.notify(MountProperty::IsShowing);
        if let Err(err) = dialog.window().widget().show_all() {
            future.finished = true;
            return Err(service(err));
        }
        Ok(future)
    }

    pub fn ask_question(&self, message: &str, choices: &[&str]) -> Result<MountRequestFuture, ToolkitError> {
        let choices: Vec<String> = choices.iter().map(|c| (*c).to_owned()).collect();
        let dialog = self.prepare(message)?;
        add_choices(&dialog, &choices)?;
        self.present(dialog, PromptKind::Question, choices)
    }

    pub fn ask_password(&self, message: &str, username: &str, domain: &str, flags: MountPasswordFlags) -> Result<MountRequestFuture, ToolkitError> {
        let dialog = self.prepare(message)?;
        dialog.add_button("_Connect", ResponseId::OK).map_err(service)?;
        dialog.add_button("_Cancel", ResponseId::CANCEL).map_err(service)?;
        dialog.set_default_response(ResponseId::OK).map_err(service)?;
        let content = dialog.get_content_area();
        let entry = |en: bool, label: &str, init: &str, secret: bool| -> Result<Option<Entry>, ToolkitError> {
            if !en { return Ok(None); }
            pack(&content, OwnedWidget::new(Label::new(label)))?;
            let e = Entry::new(init).map_err(service)?;
            if secret { e.set_visibility(false); }
            pack(&content, OwnedWidget::new(e.clone()))?;
            Ok(Some(e))
        };
        let check = |en: bool, label: &str| -> Result<Option<CheckButton>, ToolkitError> {
            if !en { return Ok(None); }
            let b = CheckButton::new(label);
            pack(&content, OwnedWidget::new(b.clone()))?;
            Ok(Some(b))
        };
        let fields = MountPasswordFields {
            username: entry(flags.username, "Username", username, false)?,
            domain: entry(flags.domain, "Domain", domain, false)?,
            password: entry(flags.password, "Password", "", true)?,
            anonymous: check(flags.anonymous, "Connect anonymously")?,
            save_session: check(flags.saving, "Remember for this session")?,
            save_permanent: check(flags.saving, "Remember permanently")?,
            hidden_volume: check(flags.encrypted_volume, "Hidden volume")?,
            system_volume: check(flags.encrypted_volume, "System volume")?,
            pim: entry(flags.encrypted_volume, "Personal iterations multiplier", "", false)?,
        };
        self.present(dialog, PromptKind::Password(fields), Vec::new())
    }

    fn bind_password_controls(&self, token: OwnerId, fields: &MountPasswordFields) -> Result<(), ToolkitError> {
        for entry in fields.entries() {
            let (weak, f) = (self.downgrade(), fields.clone());
            entry.editable().connect_text_changed(move |_| {
                if let Some(o) = weak.upgrade() {
                    if o.current_prompt(token).is_some() { o.retain_error(o.synchronize_password(&f)); }
                }
            });
        }
        for (btn, other) in [
            (fields.anonymous.clone(), None),
            (fields.save_session.clone(), fields.save_permanent.clone()),
            (fields.save_permanent.clone(), fields.save_session.clone()),
        ] {
            let Some(btn) = btn else { continue; };
            let (weak, f) = (self.downgrade(), fields.clone());
            btn.connect_toggled(move |ch| {
                let Some(o) = weak.upgrade() else { return; };
                if o.current_prompt(token).is_none() { return; }
                let res = other.as_ref().filter(|_| ch.current).map_or(Ok(()), |b| b.set_active(false).map_err(service));
                o.retain_error(res.and(o.synchronize_password(&f)));
            }).map_err(service)?;
        }
        Ok(())
    }

    fn synchronize_password(&self, fields: &MountPasswordFields) -> Result<(), ToolkitError> {
        let prompt = self.active_prompt().ok_or_else(err_stale)?;
        let anon = fields.anonymous();
        let valid = anon || fields_valid(fields)?;
        for entry in fields.entries() { entry.widget().set_sensitive(!anon).map_err(service)?; }
        prompt.dialog().set_response_sensitive(ResponseId::OK, valid).map_err(service)
    }

    pub fn show_processes(&self, message: &str, processes: &[MountProcess], choices: &[&str]) -> Result<MountRequestFuture, ToolkitError> {
        let choices: Vec<String> = choices.iter().map(|c| (*c).to_owned()).collect();
        let dialog = self.prepare(message)?;
        add_choices(&dialog, &choices)?;
        let host = WidgetBox::new(BoxOrientation::Vertical, 0);
        pack(&dialog.get_content_area(), OwnedWidget::new(host.clone()))?;
        let future = self.present(dialog, PromptKind::Processes { host, current: RefCell::new(Vec::new()) }, choices)?;
        self.update_processes(processes)?;
        Ok(future)
    }

    pub fn update_processes(&self, processes: &[MountProcess]) -> Result<(), ToolkitError> {
        let prompt = self.active_prompt().ok_or_else(err_stale)?;
        let PromptKind::Processes { host, current } = &prompt.0.kind else { return Err(err_invalid()); };
        let (token, body) = (prompt.0.token, WidgetBox::new(BoxOrientation::Vertical, 0));
        for proc in processes {
            let btn = Button::new("End process");
            let (weak, p) = (self.downgrade(), proc.clone());
            btn.connect_clicked(move |_| {
                if let Some(o) = weak.upgrade() {
                    if o.current_prompt(token).is_some() { o.0.terminate.emit(&p); }
                }
            }).map_err(service)?;
            pack(&body, OwnedWidget::new(Label::new(proc.name.clone())))?;
            pack(&body, OwnedWidget::new(btn))?;
        }
        body.widget().show().map_err(service)?;
        host.set_center_widget(Some(&OwnedWidget::new(body))).map_err(service)?;
        *current.borrow_mut() = processes.to_vec();
        Ok(())
    }

    fn reply_for(&self, prompt: &MountPrompt, response: Option<ResponseId>) -> Result<MountReply, ToolkitError> {
        match (&prompt.0.kind, response) {
            (PromptKind::Password(f), Some(ResponseId::OK)) => {
                if !f.anonymous() && !fields_valid(f)? { return Err(err_invalid()); }
                let read = |e: &Option<Entry>| e.as_ref().map(|e| e.get_text().map_err(service)).transpose();
                let active = |b: &Option<CheckButton>| b.as_ref().is_some_and(CheckButton::is_active);
                let save = if active(&f.save_permanent) { MountPasswordSave::Permanent }
                    else if active(&f.save_session) { MountPasswordSave::Session }
                    else { MountPasswordSave::Never };
                Ok(MountReply::Password(MountCredentials {
                    username: read(&f.username)?, domain: read(&f.domain)?, password: read(&f.password)?,
                    anonymous: f.anonymous(), save,
                    hidden_volume: active(&f.hidden_volume), system_volume: active(&f.system_volume),
                    pim: read(&f.pim)?.filter(|v| !v.is_empty()).map(|v| v.parse().map_err(|_| err_invalid())).transpose()?,
                }))
            }
            (_, Some(r)) if r.value() >= 0 => {
                let idx = r.value() as usize;
                if idx >= prompt.0.choices.len() { return Err(err_invalid()); }
                Ok(MountReply::Choice(idx))
            }
            _ => Ok(MountReply::Aborted),
        }
    }

    fn complete(&self, token: OwnerId, response: Option<ResponseId>, emit_reply: bool) -> Result<(), ToolkitError> {
        let Some(prompt) = self.current_prompt(token) else { return Ok(()); };
        if prompt.0.completing.replace(true) { return Ok(()); }
        let reply = self.reply_for(&prompt, response).map(Rc::new).map_err(Rc::new);
        *prompt.0.completion.borrow_mut() = Some(reply.clone());
        if let (true, Ok(r)) = (emit_reply, &reply) { self.0.reply.emit(r); }
        let retired = self.0.active.borrow_mut().take();
        self.notify(MountProperty::IsShowing);
        prompt.dialog().window().widget().destroy();
        drop(retired);
        Ok(())
    }

    pub fn abort(&self) -> Result<(), ToolkitError> {
        if let Some(p) = self.active_prompt() { self.complete(p.0.token, None, false)?; }
        Ok(())
    }
}

pub struct MountRequestFuture {
    owner: MountOperation,
    prompt: MountPrompt,
    response: ResponseFuture,
    finished: bool,
}

impl MountRequestFuture {
    pub fn prompt(&self) -> MountPrompt { self.prompt.clone() }
    pub fn cancel(&mut self) -> Result<(), ToolkitError> {
        self.owner.complete(self.prompt.0.token, None, false)
    }
}

impl Future for MountRequestFuture {
    type Output = Result<Rc<MountReply>, Rc<ToolkitError>>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let completed = self.prompt.0.completion.borrow().clone();
        if let Some(res) = completed {
            self.finished = true;
            return Poll::Ready(res);
        }
        let Poll::Ready(outcome) = Pin::new(&mut self.response).poll(cx) else { return Poll::Pending; };
        let resp = match outcome { DialogOutcome::Response(r) => Some(r), _ => None };
        self.finished = true;
        if let Err(err) = self.owner.complete(self.prompt.0.token, resp, true) {
            return Poll::Ready(Err(Rc::new(err)));
        }
        Poll::Ready(self.prompt.0.completion.borrow().clone().unwrap_or_else(|| Err(Rc::new(err_stale()))))
    }
}

impl Drop for MountRequestFuture {
    fn drop(&mut self) {
        if !self.finished && self.prompt.0.completion.borrow().is_none() {
            let _ = self.owner.complete(self.prompt.0.token, None, false);
        }
    }
}

fn pack(target: &WidgetBox, obj: OwnedWidget) -> Result<(), ToolkitError> {
    obj.widget_state().show().map_err(service)?;
    target.pack_start(obj, false, true, 0).map_err(service)?;
    Ok(())
}

fn add_choices(dialog: &DialogWindow, choices: &[String]) -> Result<(), ToolkitError> {
    for (i, choice) in choices.iter().enumerate().rev() {
        dialog.add_button(choice, ResponseId::new(i as i32)).map_err(service)?;
    }
    Ok(())
}

fn fields_valid(fields: &MountPasswordFields) -> Result<bool, ToolkitError> {
    for entry in [&fields.username, &fields.domain].into_iter().flatten() {
        if entry.get_text().map_err(service)?.is_empty() { return Ok(false); }
    }
    if let Some(pim) = &fields.pim {
        let s = pim.get_text().map_err(service)?;
        if !s.is_empty() && s.parse::<u32>().is_err() { return Ok(false); }
    }
    Ok(true)
}

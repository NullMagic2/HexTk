//! Module: hex_toolkit::widget::focus
//! Purpose: WidgetState focus, default, keyboard navigation, activation and mnemonics.
//! Provenance: GTK3.24.52 gtkwidget/gtklabel/gtkmnemonichash (LGPL-2.0-or-later).

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

const CONTAINER_TYPE_NAME: &str = "GtkContainer";

fn unavailable<E>(_: E) -> WidgetError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}

fn to_widget_err(error: ToolkitError) -> WidgetError {
    error.to_widget_error()
}

fn emit_handled_in<T>(
    signal: &Signal<T, bool>,
    value: &T,
    ids: &[HandlerId],
    interrupted: impl FnMut() -> bool,
) -> bool {
    let mut handled = false;
    signal.emit_in(value, ids, |_, r| { handled = r; r }, interrupted);
    handled
}

#[derive(Clone)]
pub(super) struct WidgetMnemonicMember {
    id: OwnerId,
    target: WeakWidgetState,
}

#[derive(Clone, Copy)]
pub(super) struct WidgetMnemonicAdmission {
    key: u32,
    id: OwnerId,
}

pub type WidgetActivationCallback = dyn Fn() -> Result<bool, WidgetError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetFocusDirection {
    TabForward,
    TabBackward,
    Up,
    Down,
    Left,
    Right,
}

impl From<crate::input::FocusDirection> for WidgetFocusDirection {
    fn from(direction: crate::input::FocusDirection) -> Self {
        match direction {
            crate::input::FocusDirection::Forward => Self::TabForward,
            crate::input::FocusDirection::Backward => Self::TabBackward,
        }
    }
}

#[derive(Clone)]
pub struct WidgetFocusRequest {
    pub widget: WidgetState,
    pub direction: WidgetFocusDirection,
}

#[derive(Clone)]
pub struct WidgetAccelRequest {
    pub widget: WidgetState,
    pub signal: String,
    stopped: Rc<Cell<bool>>,
}

impl WidgetAccelRequest {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

struct WidgetEventRuntimeBinding {
    identity: OwnerId,
    source: crate::context::WeakEventRuntime,
}

pub(crate) struct WidgetEventRuntimeScope {
    root: WidgetState,
    identity: OwnerId,
    previous: Option<WidgetEventRuntimeBinding>,
}

impl Drop for WidgetEventRuntimeScope {
    fn drop(&mut self) {
        let mut current = self.root.inner.navigation.event_runtime.borrow_mut();
        if current.as_ref().is_some_and(|b| b.identity == self.identity) {
            *current = self.previous.take();
        }
    }
}

#[derive(Default)]
struct WidgetFocusAdjustments {
    horizontal: Option<crate::adjustment::Adjustment>,
    vertical: Option<crate::adjustment::Adjustment>,
}

#[derive(Default)]
pub(super) struct WidgetNavigation {
    pub(super) default_input_group: RefCell<Option<crate::window_group::WeakWindowGroup>>,
    pub(super) native_context: RefCell<Option<crate::context::WeakMainContext>>,
    pub(super) ordinary_grab: Cell<Option<OwnerId>>,
    pub(super) bodies: RefCell<Vec<crate::widget_object::WeakOwnedWidget>>,
    pub(super) body_capture:
        RefCell<Option<Rc<dyn Fn() -> Option<crate::widget_object::OwnedWidget>>>>,
    event_runtime: RefCell<Option<WidgetEventRuntimeBinding>>,
    focus_child: RefCell<Option<WeakWidgetState>>,
    focus_chain: RefCell<Option<Vec<WeakWidgetState>>>,
    focus_adjustments: RefCell<WidgetFocusAdjustments>,
    pub(super) focus: Signal<WidgetFocusRequest, bool>,
    pub(super) move_focus: Signal<WidgetFocusRequest>,
    pub(super) keynav_failed: Signal<WidgetFocusRequest, bool>,
    keynav_failed_after: Signal<WidgetFocusRequest, bool>,
    pub(super) popup_menu: Signal<WidgetState, bool>,
    pub(super) show_help: Signal<WidgetHelpRequest, bool>,
    pub(super) show_help_after: Signal<WidgetHelpRequest, bool>,
    pub(super) tooltip_error: RefCell<Option<ToolkitError>>,
    pub(super) can_activate_accel: Signal<WidgetAccelRequest, bool>,
    can_activate_accel_after: Signal<WidgetAccelRequest, bool>,
    pub(super) settings: RefCell<Option<WidgetSettingsBinding>>,
    pub(super) settings_changed: Signal<Option<crate::settings::Settings>>,
    pub(super) bindings: RefCell<Option<Rc<WidgetBindingSource>>>,
    pub(super) binding_error: RefCell<Option<ToolkitError>>,
    pub(super) accelerators: WidgetAccelerators,
    pub(super) bell: RefCell<Option<Rc<WidgetBellBinding>>>,
    pub(super) bell_error: RefCell<Option<ToolkitError>>,
}

macro_rules! bool_flag_prop {
    ($get:ident, $set:ident, $field:ident, $variant:ident, $resize:expr) => {
        pub fn $get(&self) -> bool { self.inner.$field.get() }
        pub fn $set(&self, value: bool) -> Result<(), WidgetError> {
            self.ensure_live()?;
            let previous = self.inner.$field.replace(value);
            if previous != value {
                if $resize { self.queue_resize()?; }
                self.inner.changed.emit(&WidgetChange::$variant(PropertyChange { previous, current: value }));
            }
            Ok(())
        }
    };
}

impl WidgetState {
    pub(crate) fn attached_label(&self) -> Option<Label> {
        self.inner.label_body.borrow().clone().and_then(|l| l.upgrade())
    }

    pub(crate) fn synchronize_mnemonic_subtree(&self) -> Result<(), WidgetError> {
        for node in self.subtree()? {
            if let Some(label) = node.widget.attached_label() {
                label.synchronize_mnemonic_registration()?;
            }
        }
        Ok(())
    }

    pub(crate) fn apply_label_mnemonics_visible(
        &self,
        visible: bool,
        source_current: &dyn Fn() -> bool,
    ) -> Result<(), WidgetError> {
        for node in self.subtree()? {
            if !source_current() { return Err(unavailable(())); }
            if let Some(label) = node.widget.attached_label() {
                label.set_mnemonics_visible(visible)?;
            }
        }
        Ok(())
    }

    pub fn ensure_interactive(&self) -> Result<(), WidgetError> { self.check_ancestry(true, true) }

    bool_flag_prop!(focus_on_click, set_focus_on_click, focus_on_click, FocusOnClick, false);
    bool_flag_prop!(can_default, set_can_default, can_default, CanDefault, true);
    bool_flag_prop!(receives_default, set_receives_default, receives_default, ReceivesDefault, false);

    pub fn can_focus(&self) -> bool { self.inner.can_focus.get() }
    pub fn has_focus(&self) -> bool { self.inner.has_focus.get() }
    pub fn has_default(&self) -> bool { self.inner.has_default.get() }

    pub fn set_can_focus(&self, value: bool) -> Result<(), WidgetError> {
        if self.inner.can_focus.replace(value) == value { return Ok(()); }
        let resized = self.queue_resize();
        self.notify_property("can-focus");
        resized
    }

    pub(crate) fn notify_focus_selection(&self) { self.notify_property("is-focus"); }

    pub(super) fn notify_keyboard_tooltip_focus(&self, in_: bool) {
        let result = self.tooltip_service().and_then(|svc| match svc {
            Some(s) if in_ => s.focus_in(self),
            Some(s) => { s.focus_out(self); Ok(()) }
            None => Ok(()),
        });
        if let Err(err) = result {
            drop(self.inner.navigation.tooltip_error.replace(Some(err)));
        }
    }

    pub(crate) fn set_default_state(&self, value: bool) {
        self.inner.has_default.set(value);
        let context = self.retained_style_context().or_else(|| match self.ensure_ancestry_live() {
            Ok(()) => self.get_style_context().ok(),
            Err(ref e) if e.is(ErrorKind::Destroyed) => self.retained_default_style_context().ok(),
            Err(_) => None,
        });
        if let Some(ctx) = context {
            if value { let _ = ctx.add_class(WIDGET_DEFAULT_STYLE_CLASS); }
            else { ctx.remove_class(WIDGET_DEFAULT_STYLE_CLASS); }
        }
    }

    pub fn has_visible_focus(&self) -> Result<bool, WidgetError> {
        if !self.has_focus() { return Ok(false); }
        self.ensure_live()?;
        Ok(self.containing_window()?.is_none_or(|w| w.get_focus_visible()))
    }

    pub fn send_focus_change(&self, event: &GdkEvent, target: bool) -> bool {
        self.send_focus_change_with_target(event, &|| target)
    }

    pub(crate) fn send_window_focus_change(&self, event: &GdkEvent) -> bool {
        self.send_focus_change_with_target(event, &|| {
            event.get_native_window_owner()
                .and_then(|w| w.get_user_data())
                .and_then(|d| d.downcast_ref::<WeakWidgetState>().and_then(WeakWidgetState::upgrade))
                .is_some_and(|owner| owner.shares_state_with(self))
        })
    }

    fn send_focus_change_with_target(&self, event: &GdkEvent, target: &dyn Fn() -> bool) -> bool {
        let (GdkEventType::FocusChange, GdkEventPayload::Focus { in_ }) =
            (event.get_event_type(), event.payload())
        else { return false };
        let previous = self.get_state_flags();
        self.inner.has_focus.set(*in_);
        let (flags, focused) = (self.inner.frame.flags.get().bits(), WidgetStateFlags::FOCUSED.bits());
        self.inner.frame.flags.set(WidgetStateFlags(if *in_ { flags | focused } else { flags & !focused }));
        let handled = self.publish_state_flags_with_retained(previous, true).is_err()
            || self.emit_event(event, target());
        self.notify_property("has-focus");
        handled
    }

    pub fn is_focus(&self) -> bool {
        self.containing_window().ok().flatten()
            .and_then(|w| w.get_focus())
            .is_some_and(|o| o.widget_state().shares_state_with(self))
    }

    pub(crate) fn deselect_previous_text(&self) {
        if self.has_focus() { return; }
        let Ok(Some(window)) = self.containing_window() else { return };
        let Some(previous) = window.get_focus() else { return };
        if previous.widget_state().shares_state_with(self) { return; }
        if let Some(view) = previous.downcast_ref::<crate::text_view::TextView>() {
            view.get_buffer().deselect_at_cursor();
        } else if let Some(entry) = previous.downcast_ref::<crate::entry::Entry>() {
            entry.deselect_at_cursor();
        }
    }

    pub fn grab_focus(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !self.is_effectively_sensitive() { return Ok(false); }
        let (normal_ids, after_ids) = (self.inner.grab_focus.snapshot_ids(), self.inner.grab_focus_after.snapshot_ids());
        let stopped = Rc::new(Cell::new(false));
        self.inner.grab_focus_active.borrow_mut().push(stopped.clone());
        let interrupted = || stopped.get();
        self.inner.grab_focus.emit_in(self, &normal_ids, |_, ()| false, interrupted);
        let result = if stopped.get() { Ok(false) } else { self.inner.class.grab_focus(self) };
        if !stopped.get() {
            self.inner.grab_focus_after.emit_in(self, &after_ids, |_, ()| false, interrupted);
        }
        self.inner.grab_focus_active.borrow_mut().pop();
        if !self.is_destroyed() { self.emit_lifecycle(WidgetLifecycleKind::GrabFocus, true); }
        self.notify_property("has-focus");
        result
    }

    fn focus_ancestry(&self) -> Result<Vec<WidgetState>, WidgetError> {
        let mut path = Vec::new();
        let mut current = Some(self.clone());
        while let Some(w) = current {
            w.ensure_live()?;
            current = w.checked_container_parent()?;
            path.push(w);
        }
        Ok(path)
    }

    fn set_remembered_focus_child(&self, child: Option<&WidgetState>) -> Result<(), WidgetError> {
        if let Some(pane) = self.paned_style_owner() {
            return pane.set_focus_child(child).map_err(unavailable);
        }
        let Some(container) = self.tagged_container() else {
            let nav = &self.inner.navigation;
            drop(nav.focus_child.replace(child.map(WidgetState::downgrade)));
            let Some(child) = child else { return Ok(()) };
            let (h, v) = {
                let adj = nav.focus_adjustments.borrow();
                (adj.horizontal.clone(), adj.vertical.clone())
            };
            return crate::container::reveal_focus_child(child, h, v).map_err(to_widget_err);
        };
        let object = match child {
            None => None,
            Some(child) => {
                let body = self.capture_owned_body()?.ok_or_else(|| unavailable(()))?;
                let children = body.all_children().map_err(unavailable)?;
                Some(children.iter().find(|o| o.widget_state().shares_state_with(child)).cloned()
                    .ok_or_else(|| unavailable(()))?)
            }
        };
        container.set_focus_child(object.as_ref()).map_err(unavailable)
    }

    pub fn grab_focus_default(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !self.can_focus() { return Ok(false); }
        let path = self.focus_ancestry()?;
        let window = self.containing_window()?;
        if let Some(window) = &window {
            if let Some(previous) = window.get_focus() {
                let prev_w = previous.widget_state();
                if prev_w.shares_state_with(self) {
                    if !self.has_focus() {
                        window.set_focus_from_widget(Some(&previous)).map_err(unavailable)?;
                    }
                    return Ok(self.is_focus());
                }
                let prev_path = prev_w.focus_ancestry()?;
                let common = prev_path.iter()
                    .position(|old| path.iter().any(|new| new.shares_state_with(old)))
                    .ok_or_else(|| unavailable(()))?;
                for w in &prev_path[1..=common] { w.set_remembered_focus_child(None)?; }
            }
        } else if let [_, .., root] = path.as_slice() {
            for node in root.subtree()?.iter().skip(1) { node.widget.set_remembered_focus_child(None)?; }
        }
        for pair in path.windows(2) { pair[1].set_remembered_focus_child(Some(&pair[0]))?; }
        let Some(window) = window else { return Ok(false) };
        let Some(object) = window.find_owned_widget(self).map_err(unavailable)? else { return Ok(false) };
        window.set_focus_from_widget(Some(&object)).map_err(unavailable)?;
        Ok(self.is_focus())
    }

    pub fn grab_default(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !self.can_default() { return Ok(false); }
        let Some(window) = self.containing_window()? else { return Ok(false) };
        let object = self.capture_owning_body()?;
        window.set_default_widget(Some(&object)).map_err(to_widget_err)?;
        Ok(self.has_default())
    }

    pub fn set_activation_callback(&self, cb: Option<Rc<WidgetActivationCallback>>) -> Result<(), WidgetError> {
        self.replace_activation_callback(cb, false)
    }

    pub(crate) fn set_class_activation_callback(&self, cb: Option<Rc<WidgetActivationCallback>>) -> Result<(), WidgetError> {
        self.replace_activation_callback(cb, true)
    }

    fn replace_activation_callback(&self, cb: Option<Rc<WidgetActivationCallback>>, class: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        self.inner.activation_is_class.set(class);
        drop(self.inner.activation.replace(cb));
        Ok(())
    }

    pub fn activate(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        let callback = self.inner.activation.borrow().clone();
        if let Some(cb) = callback.as_ref().filter(|_| !self.inner.activation_is_class.get()) {
            cb()?;
            return Ok(true);
        }
        if let Some(body) = self.capture_container_body()?
            && body.emit_activation().map_err(to_widget_err)?.is_some()
        {
            return Ok(true);
        }
        callback.map_or(Ok(false), |cb| cb())
    }

    pub(super) fn activation_signal_name(&self) -> Result<Option<&'static str>, WidgetError> {
        let cb = self.inner.activation.borrow().is_some();
        let sig = match self.capture_container_body()? {
            Some(body) => body.activation_signal().map_err(to_widget_err)?,
            None => None,
        };
        Ok(sig.or(cb.then_some("activate")))
    }

    pub fn mnemonic_activate(&self, group_cycling: bool) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !self.is_effectively_sensitive() { return Ok(true); }
        if self.inner.mnemonic_action.emit_handled(&group_cycling).is_some() { return Ok(true); }
        self.ensure_live()?;
        self.inner.class.mnemonic_activate(self, group_cycling)
    }

    pub fn mnemonic_activate_default(&self, group_cycling: bool) -> Result<bool, WidgetError> {
        if let Some(label) = self.attached_label() {
            if let Some(target) = label.get_mnemonic_widget() {
                return target.mnemonic_activate(group_cycling);
            }
            let mut current = self.checked_container_parent()?;
            if current.as_ref().is_some_and(|p| p.has_style_type("GtkNotebook")) { return Ok(false); }
            while let Some(parent) = current {
                parent.ensure_live()?;
                let next = parent.checked_container_parent()?;
                if parent.can_focus()
                    || (!group_cycling && parent.activation_signal_name()?.is_some())
                    || next.as_ref().is_some_and(|n| n.has_style_type("GtkNotebook"))
                    || parent.has_style_type("GtkMenuItem")
                {
                    return parent.mnemonic_activate(group_cycling);
                }
                current = next;
            }
            self.request_error_bell().map_err(unavailable)?;
            return Ok(false);
        }
        if !group_cycling && self.activation_signal_name()?.is_some() {
            self.activate()?;
        } else if self.can_focus() {
            self.grab_focus()?;
        } else if let Err(err) = self.request_error_bell() {
            *self.inner.navigation.bell_error.borrow_mut() = Some(err);
        }
        Ok(true)
    }

    pub(super) fn admit_mnemonic_target(&self, key: u32, target: &WidgetState) -> Result<WidgetMnemonicAdmission, WidgetError> {
        self.ensure_live()?;
        target.ensure_live()?;
        let key = crate::keysym::lower_keyval(key);
        let mut targets = self.inner.mnemonic_targets.borrow_mut();
        targets.retain(|_, g| { g.retain(|m| m.target.is_alive()); !g.is_empty() });
        let id = OwnerId::new();
        targets.entry(key).or_default().push(WidgetMnemonicMember { id, target: target.downgrade() });
        Ok(WidgetMnemonicAdmission { key, id })
    }

    pub(super) fn retire_mnemonic_admission(&self, admission: WidgetMnemonicAdmission) -> bool {
        let mut targets = self.inner.mnemonic_targets.borrow_mut();
        let Some(group) = targets.get_mut(&admission.key) else { return false };
        let before = group.len();
        group.retain(|m| m.id != admission.id);
        let removed = group.len() != before;
        if group.is_empty() { targets.remove(&admission.key); }
        removed
    }

    fn mnemonic_members(&self, key: u32) -> Vec<WidgetMnemonicMember> {
        self.inner.mnemonic_targets.borrow().get(&crate::keysym::lower_keyval(key)).cloned().unwrap_or_default()
    }

    pub(crate) fn has_mnemonic_target(&self, key: u32) -> bool {
        self.mnemonic_members(key).into_iter().any(|m| m.target.upgrade().is_some_and(|t| !t.is_destroyed()))
    }

    pub(crate) fn mnemonic_key_snapshot(&self) -> Result<Vec<u32>, WidgetError> {
        self.ensure_live()?;
        let mut keys: Vec<u32> = self.inner.mnemonic_targets.borrow().keys().copied().collect();
        keys.retain(|k| self.has_mnemonic_target(*k));
        Ok(keys)
    }

    pub fn activate_mnemonic_target(&self, key: u32) -> Result<bool, WidgetError> {
        self.ensure_interactive()?;
        let key = crate::keysym::lower_keyval(key);
        let members = self.mnemonic_members(key);
        let mut candidates: Vec<WidgetState> = Vec::new();
        for m in &members {
            let Some(t) = m.target.upgrade() else { continue };
            if t.ensure_interactive().is_err() || !t.get_mapped() { continue; }
            let Some(native) = t.get_window() else { continue };
            if !native.is_logically_viewable().map_err(unavailable)? { continue; }
            if !candidates.iter().any(|o| o.shares_state_with(&t)) { candidates.push(t); }
        }
        let Some(chosen) = candidates.first() else { return Ok(false) };
        {
            let mut targets = self.inner.mnemonic_targets.borrow_mut();
            let Some(group) = targets.get_mut(&key) else { return Ok(false) };
            let matches = |m: &WidgetMnemonicMember| {
                m.target.as_weak().as_ptr() == Rc::as_ptr(&chosen.inner) && members.iter().any(|o| o.id == m.id)
            };
            if !group.iter().any(matches) { return Ok(false); }
            let (rotated, kept): (Vec<_>, Vec<_>) = std::mem::take(group).into_iter().partition(matches);
            *group = kept;
            group.extend(rotated);
        }
        chosen.mnemonic_activate(candidates.len() > 1)
    }

    pub(super) fn prepare_mnemonic_label_link(&self) -> Result<(), WidgetError> {
        self.ensure_live()?;
        self.inner.mnemonic_labels.borrow_mut().retain(|l| l.is_alive());
        self.inner.mnemonic_target_watchers.borrow_mut().retain(|l| l.is_alive());
        Ok(())
    }

    pub(super) fn unlink_mnemonic_label(&self, identity: *const LabelInner) {
        self.inner.mnemonic_labels.borrow_mut().retain(|l| l.as_weak().as_ptr() != identity);
        self.inner.mnemonic_target_watchers.borrow_mut().retain(|l| l.as_weak().as_ptr() != identity);
    }

    pub(super) fn clear_window_focus_and_default(&self) -> Result<(), WidgetError> {
        let (Some(parent), Some(window)) = (self.checked_container_parent()?, self.containing_window()?) else {
            return Ok(());
        };
        let inside = |t: WidgetState| -> Result<bool, WidgetError> { Ok(t.shares_state_with(self) || t.is_ancestor(self)?) };
        let (container, pane) = (parent.tagged_container(), parent.paned_style_owner());
        let selected = container.as_ref().and_then(|c| c.focus_child()).is_some_and(|o| o.widget_state().shares_state_with(self))
            || pane.as_ref().and_then(|p| p.focus_child()).is_some_and(|w| w.shares_state_with(self));
        if (selected || (container.is_none() && pane.is_none()))
            && let Some(focused) = window.get_focus()
            && inside(focused.widget_state())?
        {
            window.set_focus(None).map_err(unavailable)?;
        }
        if !self.has_style_type("GtkPopover")
            && let Some(default) = window.get_default_widget()
            && inside(default.widget_state())?
        {
            window.set_default_widget(None).map_err(unavailable)?;
        }
        Ok(())
    }

    pub(super) fn prepare_unparent_focus(&self) -> Result<(), WidgetError> {
        let Some(parent) = self.checked_container_parent()? else { return Ok(()) };
        self.clear_window_focus_and_default()?;
        if let Some(pane) = parent.paned_style_owner()
            && pane.focus_child().is_some_and(|f| f.shares_state_with(self))
        {
            pane.set_focus_child(None).map_err(unavailable)?;
        }
        if let Some(container) = parent.tagged_container()
            && container.focus_child().is_some_and(|c| c.widget_state().shares_state_with(self))
        {
            container.set_focus_child(None).map_err(unavailable)?;
        }
        let slot = &parent.inner.navigation.focus_child;
        if slot.borrow().as_ref().and_then(WeakWidgetState::upgrade).is_some_and(|c| c.shares_state_with(self)) {
            drop(slot.take());
        }
        Ok(())
    }

    pub(crate) fn clear_window_focus_ancestors(&self, window: &crate::window::Window) -> Result<(), WidgetError> {
        let in_window = self.containing_window()?.is_some_and(|a| a.widget().shares_state_with(&window.widget()));
        if !in_window || !window.get_focus().is_some_and(|f| f.widget_state().shares_state_with(self)) {
            return Err(unavailable(()));
        }
        for ancestor in self.focus_ancestry()?.iter().skip(1) {
            ancestor.set_remembered_focus_child(None)?;
        }
        Ok(())
    }

    fn event_runtime_root(&self) -> Result<Self, WidgetError> {
        let mut current = self.clone();
        loop {
            current.ensure_live()?;
            match current.checked_container_parent()? {
                Some(parent) => current = parent,
                None => return Ok(current),
            }
        }
    }

    pub(crate) fn scope_event_runtime(&self, source: &crate::context::EventRuntime) -> Result<WidgetEventRuntimeScope, WidgetError> {
        let root = self.event_runtime_root()?;
        let identity = OwnerId::new();
        let previous = root.inner.navigation.event_runtime.replace(Some(WidgetEventRuntimeBinding {
            identity,
            source: source.downgrade(),
        }));
        Ok(WidgetEventRuntimeScope { root, identity, previous })
    }

    pub fn timer_event_runtime(&self) -> Result<Option<crate::context::EventRuntime>, WidgetError> {
        if let Some(r) = self.current_event_runtime()? { return Ok(Some(r)); }
        Ok(self.containing_window()?.and_then(|w| w.decoration_runtime()))
    }

    pub(crate) fn current_event_runtime(&self) -> Result<Option<crate::context::EventRuntime>, WidgetError> {
        let root = self.event_runtime_root()?;
        let src = root.inner.navigation.event_runtime.borrow().as_ref().map(|b| b.source.clone());
        Ok(src.and_then(|s| s.upgrade()))
    }

    pub(super) fn retire_navigation_handlers(&self) {
        let nav = &self.inner.navigation;
        nav.focus.disconnect_all();
        nav.move_focus.disconnect_all();
        nav.keynav_failed.disconnect_all();
        nav.keynav_failed_after.disconnect_all();
        nav.popup_menu.disconnect_all();
        nav.show_help.disconnect_all();
        nav.show_help_after.disconnect_all();
        nav.can_activate_accel.disconnect_all();
        nav.can_activate_accel_after.disconnect_all();
        self.inner.mnemonic_action.disconnect_all();
        self.inner.direction_changed.disconnect_all();
        self.inner.child_notifications.disconnect_all();
    }

    pub fn child_focus(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !self.is_effectively_visible() || !self.is_effectively_sensitive() { return Ok(false); }
        if !self.can_focus() && !self.has_style_type(CONTAINER_TYPE_NAME) { return Ok(false); }
        let request = WidgetFocusRequest { widget: self.clone(), direction };
        if self.inner.navigation.focus.emit_handled(&request).is_some() { return Ok(true); }
        if self.is_destroyed() { return Ok(false); }
        self.inner.class.focus(&request)
    }

    pub fn focus_class_default(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        if self.has_style_type(CONTAINER_TYPE_NAME) {
            self.ensure_live()?;
            let children = crate::container::all_focus_children(self).map_err(to_widget_err)?;
            crate::container::container_focus(self, children, direction).map_err(to_widget_err)
        } else {
            self.focus_default()
        }
    }

    pub fn get_focus_child(&self) -> Option<WidgetState> {
        if let Some(c) = self.tagged_container() { return c.focus_child().map(|x| x.widget_state()); }
        if let Some(p) = self.paned_style_owner() { return p.focus_child(); }
        self.inner.navigation.focus_child.borrow().clone()
            .and_then(|c| c.upgrade()).filter(|c| !c.is_destroyed())
    }

    pub fn set_focus_chain(&self, chain: &[WidgetState]) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if let Some(container) = self.tagged_container() {
            let mut objects = Vec::with_capacity(chain.len());
            for w in chain {
                objects.push(w.capture_owned_body()?.ok_or_else(|| unavailable(()))?);
            }
            container.set_focus_chain(&objects);
            return Ok(());
        }
        drop(self.inner.navigation.focus_chain.replace(Some(chain.iter().map(WidgetState::downgrade).collect())));
        Ok(())
    }

    pub fn get_focus_chain(&self) -> Option<Vec<WidgetState>> {
        if let Some(c) = self.tagged_container() {
            return Some(c.focus_chain()?.iter().map(|x| x.widget_state()).collect());
        }
        self.inner.navigation.focus_chain.borrow().as_ref().map(|chain| {
            chain.iter().filter_map(WeakWidgetState::upgrade).filter(|c| !c.is_destroyed()).collect()
        })
    }

    pub fn unset_focus_chain(&self) {
        if let Some(c) = self.tagged_container() { c.unset_focus_chain(); }
        else { drop(self.inner.navigation.focus_chain.take()); }
    }

    pub fn set_focus_hadjustment(&self, adj: Option<crate::adjustment::Adjustment>) {
        match self.tagged_container() {
            Some(c) => c.set_focus_hadjustment(adj),
            None => {
                let prev = std::mem::replace(&mut self.inner.navigation.focus_adjustments.borrow_mut().horizontal, adj);
                drop(prev);
            }
        }
    }

    pub fn set_focus_vadjustment(&self, adj: Option<crate::adjustment::Adjustment>) {
        match self.tagged_container() {
            Some(c) => c.set_focus_vadjustment(adj),
            None => {
                let prev = std::mem::replace(&mut self.inner.navigation.focus_adjustments.borrow_mut().vertical, adj);
                drop(prev);
            }
        }
    }

    pub fn focus_default(&self) -> Result<bool, WidgetError> {
        if !self.can_focus() || self.is_focus() { return Ok(false); }
        self.grab_focus()?;
        Ok(true)
    }

    pub fn move_focus(&self, direction: WidgetFocusDirection) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let req = WidgetFocusRequest { widget: self.clone(), direction };
        self.inner.navigation.move_focus.emit(&req);
        if !self.is_destroyed() { self.inner.class.move_focus(&req)?; }
        Ok(())
    }

    pub(crate) fn move_focus_default(&self, direction: WidgetFocusDirection) -> Result<(), WidgetError> {
        let toplevel = self.get_toplevel()?;
        if !self.shares_state_with(&toplevel) && toplevel.is_toplevel() {
            toplevel.move_focus(direction)?;
        }
        Ok(())
    }

    pub fn keynav_failed(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        let nav = &self.inner.navigation;
        let req = WidgetFocusRequest { widget: self.clone(), direction };
        let (normal, after) = (nav.keynav_failed.snapshot_ids(), nav.keynav_failed_after.snapshot_ids());
        Ok(emit_handled_in(&nav.keynav_failed, &req, &normal, || false)
            || self.inner.class.keynav_failed(&req)?
            || emit_handled_in(&nav.keynav_failed_after, &req, &after, || false))
    }

    pub fn popup_menu(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if self.inner.navigation.popup_menu.emit_handled(self).is_some() { return Ok(true); }
        if self.is_destroyed() { return Ok(false); }
        self.inner.class.popup_menu(self)
    }

    pub fn can_activate_accel(&self, signal: &str) -> Result<bool, WidgetError> {
        self.query_can_activate_accel(signal, |req| self.inner.class.can_activate_accel(req))
    }

    pub fn can_activate_accel_default(&self) -> Result<bool, WidgetError> {
        if !self.is_effectively_sensitive() || !self.is_drawable() { return Ok(false); }
        let Some(window) = self.get_window() else { return Ok(false) };
        window.is_logically_viewable().map_err(unavailable)
    }

    pub(super) fn query_can_activate_accel(
        &self,
        signal: &str,
        query: impl FnOnce(&WidgetAccelRequest) -> Result<bool, WidgetError>,
    ) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        let _body = self.capture_owned_body()?;
        let nav = &self.inner.navigation;
        let stopped = Rc::new(Cell::new(false));
        let req = WidgetAccelRequest { widget: self.clone(), signal: signal.to_owned(), stopped: stopped.clone() };
        let (ordinary, after) = (nav.can_activate_accel.snapshot_ids(), nav.can_activate_accel_after.snapshot_ids());
        let interrupted = || stopped.get() || self.is_destroyed();
        if emit_handled_in(&nav.can_activate_accel, &req, &ordinary, interrupted) { return Ok(true); }
        if interrupted() { return Ok(false); }
        if query(&req)? { return Ok(true); }
        if interrupted() { return Ok(false); }
        Ok(emit_handled_in(&nav.can_activate_accel_after, &req, &after, interrupted))
    }

    crate::signal_methods! {
        pub connect_ret connect_keynav_failed(&WidgetFocusRequest, bool) => [inner.navigation.keynav_failed];
        pub connect_ret connect_keynav_failed_after(&WidgetFocusRequest, bool) => [inner.navigation.keynav_failed_after];
    }

    pub fn set_keynav_failed_handler_blocked(&self, handler: HandlerId, blocked: bool) -> bool {
        let nav = &self.inner.navigation;
        nav.keynav_failed.set_blocked(handler, blocked) || nav.keynav_failed_after.set_blocked(handler, blocked)
    }

    pub fn connect_popup_menu(&self, cb: impl Fn(&WidgetState) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.navigation.popup_menu, cb)
    }

    pub fn disconnect_navigation(&self, id: HandlerId) -> bool {
        let nav = &self.inner.navigation;
        nav.focus.disconnect(id)
            || nav.move_focus.disconnect(id)
            || nav.keynav_failed.disconnect(id)
            || nav.keynav_failed_after.disconnect(id)
            || nav.popup_menu.disconnect(id)
            || nav.can_activate_accel.disconnect(id)
            || nav.can_activate_accel_after.disconnect(id)
    }
}

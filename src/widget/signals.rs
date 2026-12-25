//! Module: hex_toolkit::widget::signals
//! Purpose: WidgetState event dispatch, notify/child-notify, properties, actions and accels.
//! Provenance: GTK3.24.52 gtkwidget (LGPL-2.0-or-later) / GLib 2.84 gsignal (LGPL-2.1-or-later).

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

fn unavail_err() -> WidgetError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}
fn wrong_prop_value() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget property: wrong value")
}
fn binding_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Action, kind, msg)
}
fn sel_err(kind: ErrorKind, label: &str, err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Io, kind, format!("widget selection: {label}: {err:?}"))
}

#[derive(Clone)]
pub struct WidgetChildNotification {
    pub widget: WidgetState,
    pub property: Rc<str>,
}

#[derive(Clone)]
pub enum WidgetPropertyValue {
    Window(Option<crate::gdk_window::GdkWindow>),
    Events(crate::gdk_event::GdkEventMask),
    Float(f64),
    Bool(bool),
    Integer(i32),
    Alignment(WidgetAlignment),
    Name(Option<Rc<str>>),
    Widget(Option<WidgetState>),
}

#[derive(Clone)]
pub struct WidgetPropertyNotification {
    pub name: &'static str,
    pub value: WidgetPropertyValue,
}

#[derive(Clone)]
pub struct WidgetNotifyEvent {
    pub widget: WidgetState,
    pub name: &'static str,
}

#[derive(Clone, Copy)]
enum WidgetNotifyFilter {
    Any,
    Detail(&'static str),
    Details(&'static [&'static str]),
    Base,
}

impl WidgetNotifyFilter {
    fn matches(self, name: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Detail(d) => d == name,
            Self::Details(ds) => ds.contains(&name),
            Self::Base => widget_base_property_name(name),
        }
    }
}

#[derive(Default)]
pub(super) struct WidgetNotifications {
    signal: Signal<WidgetNotifyEvent>,
    class: RefCell<Option<Rc<dyn Fn(&WidgetNotifyEvent)>>>,
    ever_observed: Cell<bool>,
    handlers: RefCell<BTreeMap<HandlerId, WidgetNotifyFilter>>,
    freeze_depth: Cell<usize>,
    pending: RefCell<Vec<&'static str>>,
    active: RefCell<BTreeMap<&'static str, Rc<Cell<bool>>>>,
}

pub struct WidgetNotifyFreeze(WidgetState);
impl WidgetNotifyFreeze {
    pub fn finish(self) {}
}
impl Drop for WidgetNotifyFreeze {
    fn drop(&mut self) { self.0.thaw_notify(); }
}

fn widget_base_property_name(name: &str) -> bool {
    matches!(name,
        "events" | "scale-factor" | "window" | "app-paintable" | "composite-child"
        | "double-buffered" | "opacity" | "visible" | "sensitive" | "focus-on-click"
        | "can-default" | "receives-default" | "can-focus" | "no-show-all" | "has-focus"
        | "is-focus" | "has-default" | "name" | "has-tooltip" | "tooltip-text" | "tooltip-markup"
        | "parent" | "halign" | "valign" | "margin-left" | "margin-right" | "margin-top"
        | "margin-bottom" | "margin-start" | "margin-end" | "margin" | "width-request"
        | "height-request" | "hexpand" | "vexpand" | "hexpand-set" | "vexpand-set"
        | "expand" | "style"
    )
}

enum ChildPropertyDeclaration {
    Builtin(crate::widget_path::WidgetPathType),
    Installed(crate::container::ContainerPropertySpec),
}

pub(super) struct PendingChildNotification {
    pub(super) property: Rc<str>,
    declaration: ChildPropertyDeclaration,
}

impl PendingChildNotification {
    fn same_specification(&self, other: &Self) -> bool {
        self.property == other.property && match (&self.declaration, &other.declaration) {
            (ChildPropertyDeclaration::Builtin(l), ChildPropertyDeclaration::Builtin(r)) => l == r,
            (ChildPropertyDeclaration::Installed(l), ChildPropertyDeclaration::Installed(r)) => l.installation() == r.installation(),
            _ => false,
        }
    }
}

pub(super) struct ChildNotifyEmission {
    restart: Cell<bool>,
}

pub struct WidgetGrabNotifyRequest {
    pub widget: WidgetState,
    pub was_shadowed: bool,
    pub shadowed: bool,
    pub device: Option<crate::gdk_device::GdkDevice>,
    stopped: Rc<Cell<bool>>,
}
impl WidgetGrabNotifyRequest {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

#[derive(Default)]
pub(super) struct WidgetGrabNotifications {
    normal: Signal<WidgetGrabNotifyRequest>,
    after: Signal<WidgetGrabNotifyRequest>,
}

impl WidgetState {
    pub(super) fn connect_live<T, R>(
        &self,
        signal: &Signal<T, R>,
        callback: impl Fn(&T) -> R + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(signal.connect(callback))
    }

    fn attached_button(&self) -> Option<Button> {
        self.inner.styling.button.borrow().as_ref().and_then(WeakButton::upgrade)
    }

    pub fn connect_grab_notify(
        &self,
        after: bool,
        callback: impl Fn(&WidgetGrabNotifyRequest) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        let s = &self.inner.grab_notifications;
        self.connect_live(if after { &s.after } else { &s.normal }, callback)
    }

    pub fn disconnect_grab_notify(&self, handler: HandlerId) -> bool {
        self.inner.grab_notifications.normal.disconnect(handler)
            || self.inner.grab_notifications.after.disconnect(handler)
    }

    fn dispatch_grab_notify(
        &self,
        was_shadowed: bool,
        shadowed: bool,
        device: Option<&crate::gdk_device::GdkDevice>,
        source_current: &dyn Fn() -> bool,
    ) {
        let s = &self.inner.grab_notifications;
        let req = WidgetGrabNotifyRequest {
            widget: self.clone(), was_shadowed, shadowed, device: device.cloned(),
            stopped: Rc::new(Cell::new(false)),
        };
        let (normal_ids, after_ids) = (s.normal.snapshot_ids(), s.after.snapshot_ids());
        let interrupted = || req.stopped.get() || self.is_destroyed() || !source_current();
        if !interrupted() {
            self.inner.class.grab_notify(self, was_shadowed);
            for (sig, ids) in [(&s.normal, normal_ids), (&s.after, after_ids)] {
                if interrupted() { break; }
                sig.emit_in(&req, &ids, |_, ()| false, interrupted);
            }
        }
    }

    pub(crate) fn notify_grab_subtree(
        &self,
        old: Option<&WidgetState>,
        new: Option<&WidgetState>,
        device: Option<&crate::gdk_device::GdkDevice>,
        crossings: &mut crate::event_controller::PolicyCrossingState,
        source_current: impl Fn() -> bool,
    ) -> Result<(), WidgetError> {
        if old.is_none_or(|o| self.shares_state_with(o)) && new.is_none_or(|n| self.shares_state_with(n)) {
            return Ok(());
        }
        let mut inside = Vec::new();
        let nodes = self.subtree_filtered(|w, parent| {
            let p = parent.map_or((false, false), |p| inside[p]);
            let st = (p.0 || old.is_some_and(|o| w.shares_state_with(o)), p.1 || new.is_some_and(|n| w.shares_state_with(n)));
            inside.push(st);
            Ok((old.is_some() && !st.0) || (new.is_some() && !st.1))
        })?;
        let mut order = Vec::with_capacity(nodes.len());
        let mut stack = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            while let Some(&top) = stack.last() {
                if Some(top) == node.parent { break; }
                order.push(top);
                stack.pop();
            }
            stack.push(i);
        }
        order.extend(stack.into_iter().rev());
        for i in order {
            if !source_current() { break; }
            let w = &nodes[i].widget;
            let (was, now) = (old.is_some() && !inside[i].0, new.is_some() && !inside[i].1);
            if was == now { continue; }
            let current = || source_current() && !w.is_destroyed();
            if let Err(err) = crossings.notify_widget(w, old, new, device, was, now, &current) {
                crossings.note_failure(err);
            }
            if current() { w.dispatch_grab_notify(was, now, device, &current); }
        }
        Ok(())
    }

    pub fn connect_event(&self, cb: impl Fn(&WidgetEvent) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.generic_event, cb)
    }

    pub fn connect_specific_event(&self, kind: WidgetEventKind, cb: impl Fn(&WidgetEvent) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        let sig = self.inner.specific_events.borrow_mut().entry(kind).or_default().clone();
        self.connect_live(&sig, cb)
    }

    pub fn connect_specific_event_after(&self, kind: WidgetEventKind, cb: impl Fn(&WidgetEvent) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        let sig = self.inner.specific_events.borrow_mut().entry(kind).or_default().clone();
        Ok(sig.connect_after(cb))
    }

    pub fn disconnect_event(&self, handler: HandlerId) -> bool {
        let signals: Vec<_> = self.inner.specific_events.borrow().values().cloned().collect();
        self.inner.generic_event.disconnect(handler)
            || self.inner.after_event.disconnect(handler)
            || signals.into_iter().any(|s| s.disconnect(handler))
    }

    fn event_kind(event: &GdkEvent) -> Option<WidgetEventKind> {
        use GdkEventType as T;
        use WidgetEventKind as K;
        Some(match event.get_event_type() {
            T::ButtonPress | T::DoubleButtonPress | T::TripleButtonPress => K::ButtonPress,
            T::ButtonRelease => K::ButtonRelease,
            T::MotionNotify => K::Motion,
            T::Scroll => K::Scroll,
            T::TouchBegin | T::TouchUpdate | T::TouchEnd | T::TouchCancel => K::Touch,
            T::Delete => K::Delete,
            T::Destroy => K::Destroy,
            T::KeyPress => K::KeyPress,
            T::KeyRelease => K::KeyRelease,
            T::EnterNotify => K::Enter,
            T::LeaveNotify => K::Leave,
            T::FocusChange => if matches!(event.payload(), GdkEventPayload::Focus { in_: true }) { K::FocusIn } else { K::FocusOut },
            T::Configure => K::Configure,
            T::Map => K::Map,
            T::Unmap => K::Unmap,
            T::WindowState => K::WindowState,
            T::PropertyNotify => K::Property,
            T::SelectionClear => K::SelectionClear,
            T::SelectionRequest => K::SelectionRequest,
            T::SelectionNotify => K::SelectionNotify,
            T::ProximityIn => K::ProximityIn,
            T::ProximityOut => K::ProximityOut,
            T::VisibilityNotify => K::Visibility,
            T::GrabBroken => K::GrabBroken,
            T::Damage => K::Damage,
            _ => return None,
        })
    }

    fn dispatch_specific_event(&self, event: &WidgetEvent, kind: WidgetEventKind) -> bool {
        use WidgetEventKind as K;
        let sig = self.inner.specific_events.borrow().get(&kind).cloned();
        if sig.as_ref().is_some_and(|s| s.emit_phase_handled(event, false)) { return true; }
        if self.is_destroyed() && !matches!(kind, K::FocusIn | K::FocusOut) { return true; }
        let c = &self.inner.class;
        let handled = match kind {
            K::ButtonPress => c.button_press_event(event),
            K::ButtonRelease => c.button_release_event(event),
            K::Motion => c.motion_notify_event(event),
            K::Scroll => c.scroll_event(event),
            K::Touch => c.touch_event(event),
            K::Delete => c.delete_event(event),
            K::Destroy => c.destroy_event(event),
            K::KeyPress => c.key_press_event(event),
            K::KeyRelease => c.key_release_event(event),
            K::Enter => c.enter_notify_event(event),
            K::Leave => c.leave_notify_event(event),
            K::FocusIn => c.focus_in_event(event),
            K::FocusOut => c.focus_out_event(event),
            K::Configure => c.configure_event(event),
            K::Map => c.map_event(event),
            K::Unmap => c.unmap_event(event),
            K::WindowState => c.window_state_event(event),
            K::Property => c.property_notify_event(event),
            K::SelectionClear => c.selection_clear_event(event),
            K::SelectionRequest => c.selection_request_event(event),
            K::SelectionNotify => c.selection_notify_event(event),
            K::ProximityIn => c.proximity_in_event(event),
            K::ProximityOut => c.proximity_out_event(event),
            K::Visibility => c.visibility_notify_event(event),
            K::GrabBroken => c.grab_broken_event(event),
            K::Damage => c.damage_event(event),
        };
        handled || sig.is_some_and(|s| s.emit_phase_handled(event, true))
    }

    pub fn emit_event(&self, event: &GdkEvent, target: bool) -> bool { self.dispatch_event(event, target, false) }

    pub fn event(&self, event: &GdkEvent) -> bool {
        if !self.realized_for_event(event) || event.get_event_type() == GdkEventType::Expose
            || !self.event_window_still_viewable(event)
        {
            return true;
        }
        let target = self.resolved_event_window(event).is_some_and(|w| {
            w.get_user_data().and_then(|d| d.downcast::<WeakWidgetState>().ok())
                .and_then(|o| o.upgrade()).is_some_and(|o| o.shares_state_with(self))
        });
        self.dispatch_event(event, target, true)
    }

    fn realized_for_event(&self, event: &GdkEvent) -> bool {
        event.get_event_type() == GdkEventType::FocusChange || self.get_realized()
    }

    fn resolved_event_window(&self, event: &GdkEvent) -> Option<crate::gdk_window::GdkWindow> {
        if let Some(w) = event.get_native_window_owner() { return Some(w); }
        let id_info = event.get_window()?;
        let id = u32::try_from(id_info.native_id()).ok()?;
        let w = self.get_window()?.native_display().lookup_native_window(id)?;
        (w.get_display() == *id_info.display()).then_some(w)
    }

    fn event_window_still_viewable(&self, event: &GdkEvent) -> bool {
        use GdkEventType as T;
        if !matches!(event.get_event_type(),
            T::Expose | T::MotionNotify | T::ButtonPress | T::DoubleButtonPress
            | T::TripleButtonPress | T::KeyPress | T::EnterNotify | T::ProximityIn | T::Scroll
        ) || (event.get_native_window_owner().is_none() && event.get_window().is_none()) {
            return true;
        }
        self.resolved_event_window(event).is_some_and(|w| w.is_logically_viewable().unwrap_or(false))
    }

    fn dispatch_event(&self, event: &GdkEvent, target: bool, realized_only: bool) -> bool {
        let retained_focus = event.get_event_type() == GdkEventType::FocusChange;
        let ok = if retained_focus { self.check_ancestry_with_retained(false, false, true) } else { self.ensure_ancestry_live() };
        if ok.is_err() || event.get_event_type() == GdkEventType::Expose { return true; }
        let event = WidgetEvent { widget: self.clone(), event: event.clone(), target };
        let live = || retained_focus || !self.is_destroyed();
        let realized_only = realized_only || self.realized_for_event(&event.event);
        let mut handled = target && self.dispatch_event_controllers(&event.event, PropagationPhase::Target);
        if !live() { return true; }
        let generic = self.inner.generic_event.emit_handled(&event).is_some();
        handled |= generic;
        if !generic && live() { handled |= self.inner.class.event(&event); }
        let unrealized = || realized_only && !self.realized_for_event(&event.event);
        handled |= unrealized();
        if live() && !handled {
            if let Some(kind) = Self::event_kind(&event.event) {
                if let GdkEventPayload::Focus { in_ } = event.event.payload() { self.notify_keyboard_tooltip_focus(*in_); }
                handled = self.dispatch_specific_event(&event, kind);
            } else if matches!(event.event.get_event_type(), GdkEventType::TouchpadSwipe | GdkEventType::TouchpadPinch) {
                handled = self.dispatch_event_controllers(&event.event, PropagationPhase::Bubble);
            }
        }
        if !live() || unrealized() { return true; }
        self.inner.after_event.emit(&event);
        handled
    }

    pub(crate) fn attach_event_controller(&self, controller: crate::event_controller::EventController) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if !controller.get_widget().is_some_and(|w| w.shares_state_with(self)) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: parent mismatch"));
        }
        let mut ctrls = self.inner.controllers.borrow_mut();
        if !ctrls.iter().any(|c| c.same_controller(&controller)) { ctrls.insert(0, controller); }
        Ok(())
    }

    pub(crate) fn detach_event_controller(&self, controller: &crate::event_controller::EventController) -> bool {
        let mut ctrls = self.inner.controllers.borrow_mut();
        ctrls.iter().position(|c| c.same_controller(controller)).map(|i| ctrls.remove(i)).is_some()
    }

    pub(crate) fn event_controllers(&self) -> Vec<crate::event_controller::EventController> {
        self.inner.controllers.borrow().clone()
    }

    pub fn dispatch_event_controllers(&self, event: &GdkEvent, phase: PropagationPhase) -> bool {
        crate::event_controller::dispatch_widget(self, event, phase)
    }

    pub fn connect_child_notify(&self, cb: impl Fn(&WidgetChildNotification) + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.child_notifications, cb)
    }

    pub fn disconnect_child_notify(&self, handler: HandlerId) -> bool {
        self.inner.child_notifications.disconnect(handler)
    }

    pub fn freeze_child_notify(&self) {
        self.inner.child_notify_freezes.set(self.inner.child_notify_freezes.get() + 1);
    }

    pub fn child_notify(&self, property: &str) -> Result<(), WidgetError> {
        let Some(parent) = self.checked_container_parent()? else { return Ok(()) };
        let Some(resolved) = parent.resolve_child_property_name(property)? else { return Ok(()) };
        if self.inner.child_notify_freezes.get() > 0 {
            let mut pending = self.inner.child_notify_pending.borrow_mut();
            if !pending.iter().any(|e| e.same_specification(&resolved)) { pending.insert(0, resolved); }
            return Ok(());
        }
        self.dispatch_child_properties_changed(&[resolved.property])
    }

    fn resolve_child_property_name(&self, name: &str) -> Result<Option<PendingChildNotification>, WidgetError> {
        let (qualifier, name) = name.split_once("::").map_or((None, name), |(q, n)| (Some(q), n));
        let canonical = crate::container::container_property_name(name).map_err(|_| unavail_err())?;
        let actual = self.style_class();
        let mut class = Some(actual.clone());
        if let Some(q) = qualifier {
            while let Some(c) = class.as_ref().filter(|c| c.0.type_.name() != q) { class = c.0.parent.clone(); }
            if class.is_none() { return Err(unavail_err()); }
        }
        if let Some(comp) = qualifier.is_none_or(|n| n == actual.0.type_.name()).then(|| self.tagged_container()).flatten()
            && let Some(spec) = comp.class_metadata().find_child_property(&canonical).map_err(|_| unavail_err())?
        {
            return Ok(spec.flags().readable.then(|| PendingChildNotification {
                property: Rc::from(spec.name()),
                declaration: ChildPropertyDeclaration::Installed(spec),
            }));
        }
        while let Some(c) = class {
            let n = c.0.type_.name();
            if c.0.type_.is_builtin_named(n) && builtin_widget_child_properties(n).contains(&canonical.as_str()) {
                return Ok(Some(PendingChildNotification {
                    property: Rc::from(canonical),
                    declaration: ChildPropertyDeclaration::Builtin(c.0.type_.clone()),
                }));
            }
            class = c.0.parent.clone();
        }
        Ok(None)
    }

    pub fn thaw_child_notify(&self) -> Result<(), WidgetError> {
        let depth = self.inner.child_notify_freezes.get();
        if depth == 0 { return Err(unavail_err()); }
        self.inner.child_notify_freezes.set(depth - 1);
        if depth > 1 { return Ok(()); }
        let props: Vec<_> = self.inner.child_notify_pending.take().into_iter().map(|e| e.property).collect();
        self.dispatch_child_properties_changed(&props)
    }

    pub fn dispatch_child_properties_changed(&self, properties: &[Rc<str>]) -> Result<(), WidgetError> {
        self.inner.class.dispatch_child_properties_changed(self, properties)
    }

    pub fn dispatch_child_notifications_default(&self, properties: &[Rc<str>]) -> Result<(), WidgetError> {
        let parent = self.checked_container_parent()?;
        for property in properties {
            let current = self.checked_container_parent()?;
            let same = match (&parent, &current) {
                (None, None) => true,
                (Some(a), Some(b)) => a.shares_state_with(b),
                _ => false,
            };
            if !same { break; }
            self.emit_child_notification(property.clone());
        }
        Ok(())
    }

    fn emit_child_notification(&self, property: Rc<str>) {
        let emissions = &self.inner.child_notify_emissions;
        if let Some(active) = emissions.borrow().get(&property) {
            active.restart.set(true);
            return;
        }
        let emission = Rc::new(ChildNotifyEmission { restart: Cell::new(true) });
        emissions.borrow_mut().insert(property.clone(), emission.clone());
        let notif = WidgetChildNotification { widget: self.clone(), property: property.clone() };
        let sig = &self.inner.child_notifications;
        while emission.restart.replace(false) {
            let handlers = sig.snapshot_ids();
            self.inner.class.child_notify(&notif);
            if !emission.restart.get() {
                sig.emit_in(&notif, &handlers, |_, ()| false, || emission.restart.get());
            }
        }
        let mut map = emissions.borrow_mut();
        if map.get(&property).is_some_and(|k| Rc::ptr_eq(k, &emission)) { map.remove(&property); }
    }

    pub(super) fn forward_property_change(&self, change: &WidgetChange) {
        match change {
            WidgetChange::Sensitive(_) => self.notify_property("sensitive"),
            WidgetChange::FocusOnClick(_) => self.notify_property("focus-on-click"),
            WidgetChange::CanDefault(_) => self.notify_property("can-default"),
            WidgetChange::ReceivesDefault(_) => self.notify_property("receives-default"),
            WidgetChange::Layout(v) => {
                let (prev, cur) = (v.previous, v.current);
                let notify = |n: &'static str, c: bool| { if c { self.notify_property(n); } };
                let policy = self.inner.layout_notification_policy.get().unwrap_or(LayoutNotificationPolicy {
                    direction: self.direction(), margin_order: MarginNotificationOrder::Physical,
                });
                let (b, a) = (prev.margins, cur.margins);
                let (start, end) = (b.start(policy.direction) != a.start(policy.direction), b.end(policy.direction) != a.end(policy.direction));
                notify("halign", prev.horizontal != cur.horizontal);
                notify("valign", prev.vertical != cur.vertical);
                if matches!(policy.margin_order, MarginNotificationOrder::Start) { notify("margin-start", start); }
                else if matches!(policy.margin_order, MarginNotificationOrder::End) { notify("margin-end", end); }
                notify("margin-left", b.left != a.left);
                notify("margin-right", b.right != a.right);
                notify("margin-top", b.top != a.top);
                notify("margin-bottom", b.bottom != a.bottom);
                if !matches!(policy.margin_order, MarginNotificationOrder::Start) { notify("margin-start", start); }
                if !matches!(policy.margin_order, MarginNotificationOrder::End) { notify("margin-end", end); }
                let (bs, as_) = (prev.size_request.as_signed(), cur.size_request.as_signed());
                notify("width-request", bs.0 != as_.0);
                notify("height-request", bs.1 != as_.1);
                for (r, e, pb, pa) in [
                    ("hexpand", "hexpand-set", prev.horizontal_expansion, cur.horizontal_expansion),
                    ("vexpand", "vexpand-set", prev.vertical_expansion, cur.vertical_expansion),
                ] {
                    notify(r, pb.requested != pa.requested);
                    notify(e, pb.explicitly_set != pa.explicitly_set);
                }
                let both = |l: crate::widget_layout::WidgetLayoutProperties| l.horizontal_expansion.requested && l.vertical_expansion.requested;
                notify("expand", both(prev) != both(cur));
            }
            WidgetChange::Visible(_) | WidgetChange::Destroyed | WidgetChange::ChildVisible(_) => {}
        }
    }

    pub fn connect_property_notify(&self, cb: impl Fn(&WidgetPropertyNotification) + 'static) -> HandlerId {
        self.connect_notify_filtered(WidgetNotifyFilter::Base, move |ev| {
            if let Some(value) = ev.widget.property(ev.name) {
                cb(&WidgetPropertyNotification { name: ev.name, value });
            }
        })
    }
    pub fn disconnect_property_notify(&self, handler: HandlerId) -> bool { self.disconnect_notify(handler) }

    pub(crate) fn set_notify_class(&self, cb: Option<Rc<dyn Fn(&WidgetNotifyEvent)>>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        drop(self.inner.notifications.class.replace(cb));
        self.inner.notifications.ever_observed.set(true);
        Ok(())
    }

    pub fn connect_notify(&self, detail: Option<&'static str>, cb: impl Fn(&WidgetNotifyEvent) + 'static) -> HandlerId {
        self.connect_notify_filtered(detail.map_or(WidgetNotifyFilter::Any, WidgetNotifyFilter::Detail), cb)
    }

    pub(crate) fn connect_notify_details(&self, details: &'static [&'static str], cb: impl Fn(&WidgetNotifyEvent) + 'static) -> HandlerId {
        self.connect_notify_filtered(WidgetNotifyFilter::Details(details), cb)
    }

    fn connect_notify_filtered(&self, filter: WidgetNotifyFilter, cb: impl Fn(&WidgetNotifyEvent) + 'static) -> HandlerId {
        let n = &self.inner.notifications;
        let h = n.signal.connect(cb);
        n.handlers.borrow_mut().insert(h, filter);
        n.ever_observed.set(true);
        h
    }

    pub fn disconnect_notify(&self, handler: HandlerId) -> bool {
        self.inner.notifications.handlers.borrow_mut().remove(&handler);
        self.inner.notifications.signal.disconnect(handler)
    }

    pub(super) fn disconnect_all_notify(&self) {
        self.inner.notifications.handlers.borrow_mut().clear();
        self.inner.notifications.signal.disconnect_all();
    }

    pub fn set_notify_handler_blocked(&self, handler: HandlerId, blocked: bool) -> bool {
        self.inner.notifications.signal.set_blocked(handler, blocked)
    }

    pub fn freeze_notify(&self) -> WidgetNotifyFreeze {
        let d = &self.inner.notifications.freeze_depth;
        d.set(d.get() + 1);
        WidgetNotifyFreeze(self.clone())
    }

    pub(crate) fn freeze_property_notify(&self) -> Option<WidgetNotifyFreeze> {
        self.inner.notifications.ever_observed.get().then(|| self.freeze_notify())
    }

    pub(crate) fn notify_property(&self, name: &'static str) {
        let n = &self.inner.notifications;
        if !n.ever_observed.get() { return; }
        if n.freeze_depth.get() == 0 { self.dispatch_notify(name); return; }
        let mut pending = n.pending.borrow_mut();
        if !pending.contains(&name) { pending.insert(0, name); }
    }

    fn thaw_notify(&self) {
        let n = &self.inner.notifications;
        let depth = n.freeze_depth.get() - 1;
        n.freeze_depth.set(depth);
        if depth != 0 { return; }
        for name in n.pending.take() { self.dispatch_notify(name); }
    }

    fn dispatch_notify(&self, name: &'static str) {
        let n = &self.inner.notifications;
        if let Some(restart) = n.active.borrow().get(name) { restart.set(true); return; }
        let restart = Rc::new(Cell::new(true));
        n.active.borrow_mut().insert(name, restart.clone());
        let event = WidgetNotifyEvent { widget: self.clone(), name };
        while restart.replace(false) {
            let handlers = n.signal.snapshot_ids();
            if let Some(class) = n.class.borrow().clone() { class(&event); }
            if !restart.get() {
                let ids: Vec<_> = {
                    let filters = n.handlers.borrow();
                    handlers.into_iter().filter(|id| filters.get(id).is_some_and(|f| f.matches(name))).collect()
                };
                n.signal.emit_in(&event, &ids, |_, ()| false, || restart.get());
            }
        }
        let mut active = n.active.borrow_mut();
        if active.get(name).is_some_and(|c| Rc::ptr_eq(c, &restart)) { active.remove(name); }
    }

    pub fn property(&self, name: &str) -> Option<WidgetPropertyValue> {
        use WidgetPropertyValue as V;
        Some(match name {
            "events" => V::Events(self.inner.input_policy.events.get()),
            "window" => V::Window(self.get_window()),
            "scale-factor" => V::Integer(self.get_integer_scale_factor().ok()?),
            "app-paintable" => V::Bool(self.get_app_paintable()),
            "composite-child" => V::Bool(self.composite_child()),
            "double-buffered" => V::Bool(self.get_double_buffered()),
            "opacity" => V::Float(self.get_opacity()),
            "visible" => V::Bool(self.is_visible()),
            "sensitive" => V::Bool(self.is_sensitive()),
            "focus-on-click" => V::Bool(self.focus_on_click()),
            "can-default" => V::Bool(self.can_default()),
            "receives-default" => V::Bool(self.receives_default()),
            "can-focus" => V::Bool(self.can_focus()),
            "no-show-all" => V::Bool(self.no_show_all()),
            "has-focus" => V::Bool(self.has_focus()),
            "is-focus" => V::Bool(self.is_focus()),
            "has-default" => V::Bool(self.has_default()),
            "name" => V::Name(Some(self.name().unwrap_or_else(|| Rc::from("")))),
            "has-tooltip" => V::Bool(self.get_has_tooltip()),
            "tooltip-text" => V::Name(self.get_tooltip_text().map(Rc::from)),
            "tooltip-markup" => V::Name(self.get_tooltip_markup().map(Rc::from)),
            "parent" => V::Widget(self.container_parent()),
            "halign" => V::Alignment(self.horizontal_alignment()),
            "valign" => V::Alignment(self.vertical_alignment_with_baseline()),
            "margin-left" => V::Integer(i32::from(self.margin_left())),
            "margin-right" => V::Integer(i32::from(self.margin_right())),
            "margin-top" => V::Integer(i32::from(self.margin_top())),
            "margin-bottom" => V::Integer(i32::from(self.margin_bottom())),
            "margin-start" => V::Integer(i32::from(self.margin_start())),
            "margin-end" => V::Integer(i32::from(self.margin_end())),
            "margin" => {
                let m = self.layout_properties().margins;
                V::Integer(i32::from(m.left.max(m.right).max(m.top).max(m.bottom)))
            }
            "width-request" => V::Integer(self.size_request().as_signed().0),
            "height-request" => V::Integer(self.size_request().as_signed().1),
            "hexpand" => V::Bool(self.horizontal_expand()),
            "vexpand" => V::Bool(self.vertical_expand()),
            "hexpand-set" => V::Bool(self.horizontal_expand_set()),
            "vexpand-set" => V::Bool(self.vertical_expand_set()),
            "expand" => V::Bool(self.horizontal_expand() && self.vertical_expand()),
            _ => return None,
        })
    }

    pub fn set_property(&self, name: &str, value: WidgetPropertyValue) -> Result<(), ToolkitError> {
        let _freeze = self.freeze_property_notify();
        self.set_property_unfrozen(name, &value)
    }

    pub(super) fn set_property_unfrozen(&self, name: &str, value: &WidgetPropertyValue) -> Result<(), ToolkitError> {
        use WidgetPropertyValue as V;
        match (name, value) {
            ("focus-on-click", V::Bool(v)) => return Ok(self.set_focus_on_click(*v)?),
            ("app-paintable", V::Bool(v)) => return Ok(self.set_app_paintable(*v)?),
            ("double-buffered", V::Bool(v)) => return Ok(self.set_double_buffered(*v)?),
            ("can-focus", V::Bool(v)) => return Ok(self.set_can_focus(*v)?),
            ("focus-on-click" | "app-paintable" | "double-buffered" | "can-focus", _) => return Err(wrong_prop_value()),
            _ => {}
        }
        self.ensure_live()?;
        match (name, value) {
            ("events", V::Events(_)) if self.get_realized() || !self.get_has_window() => {}
            ("events", V::Events(v)) => self.set_events(*v).map_err(|e| {
                let s = format!("{e:?}");
                if s.contains("Widget(") || s.contains("widget native: widget") { e.to_widget_error() }
                else { wrong_prop_value() }
            })?,
            ("opacity", V::Float(v)) => self.set_opacity(*v),
            ("visible", V::Bool(v)) => self.set_visible(*v)?,
            ("sensitive", V::Bool(v)) => self.set_sensitive(*v)?,
            ("can-default", V::Bool(v)) => self.set_can_default(*v)?,
            ("receives-default", V::Bool(v)) => self.set_receives_default(*v)?,
            ("no-show-all", V::Bool(v)) => self.set_no_show_all(*v)?,
            ("has-tooltip", V::Bool(v)) => self.set_has_tooltip(*v)?,
            ("tooltip-text", V::Name(v)) => self.set_tooltip_text(v.as_deref())?,
            ("tooltip-markup", V::Name(v)) => self.set_tooltip_markup(v.as_deref())?,
            ("name", V::Name(v)) => self.set_name(v.as_deref())?,
            ("halign", V::Alignment(v)) => self.set_alignment(WidgetLayoutAxis::Horizontal, *v),
            ("valign", V::Alignment(v)) => self.set_alignment(WidgetLayoutAxis::Vertical, *v),
            ("width-request", V::Integer(v)) => self.set_size_request(*v, self.size_request().as_signed().1),
            ("height-request", V::Integer(v)) => self.set_size_request(self.size_request().as_signed().0, *v),
            ("margin" | "margin-left" | "margin-right" | "margin-top" | "margin-bottom" | "margin-start" | "margin-end", V::Integer(v)) => {
                let v = i16::try_from(*v).map_err(|_| wrong_prop_value())?;
                match name {
                    "margin" => { self.set_margin_start(v); self.set_margin_end(v); self.set_margin_top(v); self.set_margin_bottom(v); }
                    "margin-left" => self.set_margin_left(v),
                    "margin-right" => self.set_margin_right(v),
                    "margin-top" => self.set_margin_top(v),
                    "margin-bottom" => self.set_margin_bottom(v),
                    "margin-start" => self.set_margin_start(v),
                    _ => self.set_margin_end(v),
                }
            }
            ("hexpand", V::Bool(v)) => self.set_expand(WidgetLayoutAxis::Horizontal, *v)?,
            ("vexpand", V::Bool(v)) => self.set_expand(WidgetLayoutAxis::Vertical, *v)?,
            ("hexpand-set", V::Bool(v)) => self.set_expand_override(WidgetLayoutAxis::Horizontal, *v)?,
            ("vexpand-set", V::Bool(v)) => self.set_expand_override(WidgetLayoutAxis::Vertical, *v)?,
            ("expand", V::Bool(v)) => self.update_layout(|p| {
                p.horizontal_expansion = WidgetExpansion { requested: *v, explicitly_set: true };
                p.vertical_expansion = p.horizontal_expansion;
            })?,
            ("has-focus" | "is-focus", V::Bool(v)) if *v => { self.grab_focus()?; }
            ("has-focus" | "is-focus", V::Bool(_)) => {}
            ("has-default", V::Bool(v)) if *v => { self.grab_default()?; }
            ("has-default", V::Bool(_)) => {}
            ("parent", V::Widget(Some(parent))) => {
                let child = self.capture_owning_body()?;
                let container = parent.capture_container_body()?.ok_or_else(unavail_err)?;
                container.add_child(&child).map_err(|e| {
                    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Io, format!("widget property: child addition: {:?}", Box::new(e)))
                })?;
            }
            ("composite-child" | "scale-factor", _) => {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::PermissionDenied, "widget property: read only"));
            }
            (name, _) if self.property(name).is_some() => return Err(wrong_prop_value()),
            _ => return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "widget property: unknown property")),
        }
        match name {
            "margin" => self.notify_property("margin"),
            "expand" => self.notify_property("expand"),
            "style" => self.notify_property("style"),
            "is-focus" => self.notify_property("is-focus"),
            _ => {}
        }
        Ok(())
    }

    pub fn connect_lifecycle(&self, cb: impl Fn(&WidgetLifecycle) + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.lifecycle.connect(false, cb))
    }

    pub(super) fn emit_lifecycle(&self, kind: WidgetLifecycleKind, live_only: bool) {
        let event = WidgetLifecycle { widget: self.clone(), kind };
        let emission = self.inner.lifecycle.begin();
        let interrupted = || live_only && self.is_destroyed();
        emission.emit(false, &event, interrupted);
        emission.emit(true, &event, interrupted);
    }
}

#[derive(Clone, Default)]
enum WidgetActionParent {
    #[default]
    Hierarchy,
    Detached,
    Anchor(WeakWidgetState),
}

#[derive(Default)]
pub(super) struct WidgetActionBinding {
    name: Option<String>,
    target: Option<crate::action::WidgetActionTarget>,
    generation: Option<OwnerId>,
    helper: Option<crate::action::WidgetActionHelper>,
    helper_creating: bool,
    presentation: Option<Rc<crate::action::WidgetActionPresentation>>,
    synchronization_error: Option<Rc<ToolkitError>>,
    parent: WidgetActionParent,
    button_routing: bool,
    activation_guard: Option<Rc<dyn Fn() -> bool>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetActionChange {
    Name,
    Target,
    Groups,
}

impl WidgetState {
    pub fn insert_action_group(&self, prefix: &str, group: Option<crate::action::WidgetActionGroup>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(unavail_err());
        }
        let retired = match group {
            Some(g) => self.inner.action_groups.borrow_mut().insert(prefix.to_owned(), g),
            None => self.inner.action_groups.borrow_mut().remove(prefix),
        };
        drop(retired);
        self.notify_action_groups_changed();
        Ok(())
    }

    pub(crate) fn notify_action_groups_changed(&self) {
        self.inner.action_binding_changed.emit(&WidgetActionChange::Groups);
    }

    pub fn get_action_group(&self, prefix: &str) -> Result<Option<crate::action::WidgetActionGroup>, WidgetError> {
        if self.is_destroyed() { return Ok(self.inner.action_groups.borrow().get(prefix).cloned()); }
        let mut w = self.clone();
        loop {
            w.ensure_live()?;
            if let Some(g) = w.inner.action_groups.borrow().get(prefix).cloned() { return Ok(Some(g)); }
            match w.action_parent()? {
                Some(p) => w = p,
                None if prefix == "app" => {
                    return Ok(w.containing_window()?.and_then(|win| win.get_application()).map(|a| a.action_group()));
                }
                None => return Ok(None),
            }
        }
    }

    pub fn get_action_name(&self) -> Option<String> { self.inner.action_binding.borrow().name.clone() }
    pub fn get_action_target_value(&self) -> Option<crate::action::WidgetActionTarget> { self.inner.action_binding.borrow().target.clone() }
    pub fn action_synchronization_error(&self) -> Option<Rc<ToolkitError>> { self.inner.action_binding.borrow().synchronization_error.clone() }

    pub fn set_action_name(&self, name: Option<&str>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let helper = self.action_helper_for_mutation();
        if self.inner.action_binding.borrow().button_routing && let Some(b) = self.attached_button() {
            b.configure_action_clicked(name.is_some());
        }
        {
            let mut binding = self.inner.action_binding.borrow_mut();
            if binding.name.as_deref() == name { return Ok(()); }
            binding.name = name.map(str::to_owned);
            binding.generation = Some(OwnerId::new());
        }
        if let Some(h) = helper { h.synchronize(crate::action::WidgetActionSyncKind::Name); }
        self.inner.action_binding_changed.emit(&WidgetActionChange::Name);
        self.notify_property("action-name");
        Ok(())
    }

    pub fn set_action_target_value(&self, target: Option<crate::action::WidgetActionTarget>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let unchanged = match (&self.inner.action_binding.borrow().target, &target) {
            (None, None) => true,
            (Some(a), Some(b)) if Rc::ptr_eq(a, b) => true,
            (Some(a), Some(b)) => match (
                a.downcast_ref::<crate::variant::VariantValue>(),
                b.downcast_ref::<crate::variant::VariantValue>(),
            ) {
                (Some(x), Some(y)) => x.equivalent(y),
                _ => false,
            },
            _ => false,
        };
        if unchanged { return Ok(()); }
        let helper = self.action_helper_for_mutation();
        let retired = {
            let mut b = self.inner.action_binding.borrow_mut();
            b.generation = Some(OwnerId::new());
            std::mem::replace(&mut b.target, target)
        };
        drop(retired);
        if let Some(h) = helper { h.synchronize(crate::action::WidgetActionSyncKind::Target); }
        self.inner.action_binding_changed.emit(&WidgetActionChange::Target);
        if self.get_action_name().is_some() { self.notify_property("action-target"); }
        Ok(())
    }

    pub(super) fn bound_action_enabled(&self) -> bool {
        let Some(name) = self.get_action_name() else { return true };
        if self.inner.action_binding.borrow().helper.is_some() { return true; }
        let Some((prefix, action)) = name.split_once('.') else { return false };
        self.get_action_group(prefix).ok().flatten().is_some_and(|g| g.enabled(action))
    }

    pub fn activate_bound_action(&self) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        let (helper, guard) = {
            let b = self.inner.action_binding.borrow();
            (b.helper.clone(), b.activation_guard.clone())
        };
        if helper.is_some_and(|h| h.reporting() || !h.snapshot().can_activate) || guard.is_some_and(|g| !g()) {
            return Ok(false);
        }
        let Some(name) = self.get_action_name() else { return Ok(false) };
        let (prefix, action) = name.split_once('.').ok_or_else(|| binding_err(ErrorKind::InvalidText, "action: invalid name"))?;
        let Some(group) = self.get_action_group(prefix)? else { return Ok(false) };
        let target = self.get_action_target_value();
        group.activate(action, target.as_deref())
    }

    pub(crate) fn set_button_action_routing(&self, enabled: bool) {
        self.inner.action_binding.borrow_mut().button_routing = enabled;
        if !enabled && let Some(b) = self.attached_button() { b.configure_action_clicked(false); }
    }

    pub(crate) fn set_action_activation_guard(&self, guard: Rc<dyn Fn() -> bool>) {
        drop(self.inner.action_binding.borrow_mut().activation_guard.replace(guard));
    }

    pub(crate) fn action_presentation(&self) -> Option<Rc<crate::action::WidgetActionPresentation>> {
        self.inner.action_binding.borrow().presentation.clone()
    }

    fn action_parent(&self) -> Result<Option<WidgetState>, WidgetError> {
        match self.inner.action_binding.borrow().parent.clone() {
            WidgetActionParent::Hierarchy => self.checked_container_parent(),
            WidgetActionParent::Detached => Ok(None),
            WidgetActionParent::Anchor(a) => a.upgrade().map(Some).ok_or_else(unavail_err),
        }
    }

    pub(crate) fn validate_action_parent(&self, parent: Option<&WidgetState>) -> Result<(), WidgetError> {
        let mut cur = parent.cloned();
        while let Some(w) = cur {
            if w.shares_state_with(self) {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Cycle, "widget: parent cycle"));
            }
            cur = w.action_parent()?;
        }
        Ok(())
    }

    pub(crate) fn set_action_parent(&self, parent: Option<&WidgetState>) -> Result<(), WidgetError> {
        self.validate_action_parent(parent)?;
        {
            let mut b = self.inner.action_binding.borrow_mut();
            b.parent = parent.map_or(WidgetActionParent::Detached, |p| WidgetActionParent::Anchor(p.downgrade()));
            b.generation = Some(OwnerId::new());
        }
        self.notify_action_groups_changed();
        Ok(())
    }

    pub(crate) fn action_ancestors(&self) -> Result<Vec<WidgetState>, WidgetError> {
        let mut widgets = Vec::new();
        let mut cur = Some(self.clone());
        while let Some(w) = cur {
            w.ensure_live()?;
            cur = w.action_parent()?;
            widgets.push(w);
        }
        Ok(widgets)
    }

    pub fn install_action_presentation(&self, pres: Option<Rc<crate::action::WidgetActionPresentation>>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let (helper, old) = {
            let mut b = self.inner.action_binding.borrow_mut();
            b.generation = Some(OwnerId::new());
            let old = std::mem::replace(&mut b.presentation, pres);
            (b.helper.clone(), old)
        };
        drop(old);
        if let Some(h) = helper { h.synchronize(crate::action::WidgetActionSyncKind::Presentation); }
        Ok(())
    }

    pub(crate) fn is_reporting_action(&self) -> bool {
        self.inner.action_binding.borrow().helper.as_ref().is_some_and(|h| h.reporting())
    }

    pub(crate) fn action_binding_snapshot(&self) -> Option<crate::action::WidgetActionBindingSnapshot> {
        self.inner.action_binding.borrow().helper.as_ref().map(|h| h.snapshot())
    }

    fn action_helper_for_mutation(&self) -> Option<crate::action::WidgetActionHelper> {
        if self.is_destroyed() { return None; }
        {
            let mut b = self.inner.action_binding.borrow_mut();
            if let Some(h) = &b.helper { return Some(h.clone()); }
            if b.helper_creating { return None; }
            b.helper_creating = true;
        }
        let created = crate::action::WidgetActionHelper::new(self);
        let mut b = self.inner.action_binding.borrow_mut();
        b.helper_creating = false;
        match created {
            Ok(h) => { b.helper = Some(h.clone()); b.synchronization_error = None; Some(h) }
            Err(e) => { b.synchronization_error = Some(Rc::new(e)); None }
        }
    }

    pub fn connect_action_binding_changed(&self, cb: impl Fn(&WidgetActionChange) + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.action_binding_changed, cb)
    }
    pub fn disconnect_action_binding_changed(&self, id: HandlerId) -> bool { self.inner.action_binding_changed.disconnect(id) }
}

pub(super) struct WidgetBindingSource {
    registry: crate::accelerator::BindingRegistry,
    target: Rc<dyn crate::accelerator::BindingTarget>,
}

struct WidgetBindingTarget<'a> {
    widget: &'a WidgetState,
    target: &'a dyn crate::accelerator::BindingTarget,
    keymap: Option<&'a crate::gdk_keymap::GdkKeymap>,
}

impl crate::accelerator::BindingTarget for WidgetBindingTarget<'_> {
    fn emit_binding_action(&self, signal: &crate::accelerator::BindingSignal) -> Result<bool, ToolkitError> {
        self.widget.ensure_live().map_err(|_| binding_err(ErrorKind::Destroyed, "binding: destroyed"))?;
        if let Some(km) = self.keymap { self.widget.check_keymap_display(km)?; }
        self.target.emit_binding_action(signal)
    }

    fn binding_sets(&self) -> Vec<String> { self.target.binding_sets() }

    fn binding_sets_result(&self) -> Result<Vec<String>, ToolkitError> {
        self.widget.ensure_live().map_err(|_| binding_err(ErrorKind::Destroyed, "binding: destroyed"))?;
        if self.keymap.is_none() { return self.target.binding_sets_result(); }
        let style_err = || binding_err(ErrorKind::Unavailable, "binding: style unavailable");
        let ctx = self.widget.get_style_context().map_err(|_| style_err())?;
        let state = crate::widget_path::WidgetPathState::from_bits(self.widget.get_state_flags().bits()).map_err(|_| style_err())?;
        let mut names = ctx.get_key_bindings(state).map_err(|_| style_err())?;
        names.extend(self.target.binding_sets_result()?);
        let mut class = Some(self.widget.style_class().0.type_.clone());
        while let Some(c) = class { names.push(c.name().to_owned()); class = c.parent(); }
        Ok(names)
    }
}

impl WidgetState {
    pub fn set_key_bindings(
        &self,
        source: Option<(crate::accelerator::BindingRegistry, Rc<dyn crate::accelerator::BindingTarget>)>,
    ) -> Result<(), WidgetError> {
        self.ensure_live()?;
        drop(self.inner.navigation.bindings.replace(source.map(|(registry, target)| Rc::new(WidgetBindingSource { registry, target }))));
        Ok(())
    }

    fn check_keymap_display(&self, keymap: &crate::gdk_keymap::GdkKeymap) -> Result<(), ToolkitError> {
        match self.get_display() {
            Ok(d) if d != keymap.get_display() => Err(binding_err(ErrorKind::InvalidArgument, "binding: display mismatch")),
            Ok(_) => Ok(()),
            Err(ref e) if format!("{e:?}").contains("MissingWindow") || format!("{e:?}").contains("missing window") => Ok(()),
            Err(_) => Err(binding_err(ErrorKind::InvalidArgument, "binding: display mismatch")),
        }
    }

    fn key_binding_source(&self) -> Result<Option<(Rc<WidgetBindingSource>, Option<crate::gdk_keymap::GdkKeymap>)>, ToolkitError> {
        self.ensure_live().map_err(|_| binding_err(ErrorKind::Destroyed, "binding: destroyed"))?;
        let Some(source) = self.inner.navigation.bindings.borrow().clone() else { return Ok(None) };
        let stale = || binding_err(ErrorKind::Stale, "binding: stale keymap");
        let keymap = match self.bound_native_screen().map_err(|_| stale())? {
            Some(s) => s.get_prepared_keymap().map_err(|_| stale())?,
            None => None,
        };
        if let Some(km) = &keymap { self.check_keymap_display(km)?; }
        Ok(Some((source, keymap)))
    }

    pub fn bindings_activate(&self, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        let Some((src, km)) = self.key_binding_source()? else { return Ok(false) };
        let km = km.ok_or_else(|| binding_err(ErrorKind::NotFound, "binding: missing keymap"))?;
        let target = WidgetBindingTarget { widget: self, target: src.target.as_ref(), keymap: Some(&km) };
        src.registry.activate_with_keymap(&target, &km, keyval, modifiers)
    }

    pub fn bindings_activate_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if !matches!(event.get_event_type(), GdkEventType::KeyPress | GdkEventType::KeyRelease) { return Ok(false); }
        let Some((src, km)) = self.key_binding_source()? else { return Ok(false) };
        let km = km.ok_or_else(|| binding_err(ErrorKind::NotFound, "binding: missing keymap"))?;
        let target = WidgetBindingTarget { widget: self, target: src.target.as_ref(), keymap: Some(&km) };
        src.registry.activate_event_with_keymap(&target, &km, event)
    }

    pub fn activate_key_bindings(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some((src, km)) = self.key_binding_source()? else { return Ok(false) };
        let target = WidgetBindingTarget { widget: self, target: src.target.as_ref(), keymap: km.as_ref() };
        match &km {
            Some(km) => src.registry.activate_event_with_keymap(&target, km, event),
            None => src.registry.activate_event(&target, event),
        }
    }

    pub(crate) fn button_event_default(&self, event: &WidgetEvent) -> bool {
        let handled = self.dispatch_event_controllers(&event.event, PropagationPhase::Bubble);
        if handled || self.is_destroyed() { return handled; }
        self.attached_button().is_some_and(|b| b.handle_input(&event.event))
    }

    pub(super) fn button_grab_notify_default(&self, was_shadowed: bool) {
        let Some(button) = self.attached_button() else { return };
        let kb = button.inner.activation_grab.borrow().as_ref().map(|g| g.device.clone());
        let shadowed = kb.as_ref().is_some_and(|d| self.event_is_shadowed(Some(d)).unwrap_or(true));
        if button.interaction().activation_deadline.is_some() && shadowed { button.finish_activation(false); }
        if !was_shadowed && !self.is_destroyed() {
            button.inner.pointer_owned.set(false);
            let mut st = button.interaction();
            st.pressed = false;
            button.interaction_changed(st);
        }
    }

    pub(crate) fn key_event_default(&self, event: &WidgetEvent) -> bool {
        let kind = event.event.get_event_type();
        if self.dispatch_event_controllers(&event.event, PropagationPhase::Bubble) { return true; }
        if self.is_destroyed() { return false; }
        if kind == GdkEventType::KeyRelease
            && let Some(b) = self.attached_button().filter(|b| b.interaction().activation_deadline.is_some())
        {
            b.finish_activation(true);
            return true;
        }
        match self.activate_key_bindings(&event.event) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => *self.inner.navigation.binding_error.borrow_mut() = Some(e),
        }
        if self.is_destroyed() { return false; }
        if kind == GdkEventType::KeyPress
            && event.event.get_keyval().is_some_and(|k| matches!(k, WIDGET_HELP_F1_KEYVAL | WIDGET_HELP_KP_F1_KEYVAL))
        {
            use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER};
            let mods = event.event.get_state().unwrap_or(0)
                & (ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META);
            let help = match mods {
                ACCEL_CONTROL => Some(WidgetHelpType::Tooltip),
                ACCEL_SHIFT => Some(WidgetHelpType::WhatsThis),
                _ => None,
            };
            if let Some(h) = help {
                match self.show_help(h) {
                    Ok(true) => return true,
                    Ok(false) => {}
                    Err(e) => *self.inner.navigation.tooltip_error.borrow_mut() = Some(e),
                }
            }
        }
        !self.is_destroyed() && self.attached_button().is_some_and(|b| b.handle_input(&event.event))
    }

    pub(super) fn touch_event_default(&self, event: &WidgetEvent) -> bool {
        let GdkEventPayload::Touch { pointer, emulating_pointer, .. } = event.event.payload() else { return false };
        if !emulating_pointer { return self.dispatch_event_controllers(&event.event, PropagationPhase::Bubble); }
        let kind = event.event.get_event_type();
        let mut handled = false;
        let mut synth = |k, payload, sig| {
            handled = event.event.pointer_synthesis(k, payload).map_or(true, |ev| {
                self.dispatch_specific_event(&WidgetEvent { widget: self.clone(), event: ev, target: false }, sig)
            });
        };
        if matches!(kind, GdkEventType::TouchBegin | GdkEventType::TouchUpdate) {
            let mut m = pointer.clone();
            if kind == GdkEventType::TouchUpdate { m.state |= crate::gdk_event::GDK_BUTTON1_MASK; }
            synth(GdkEventType::MotionNotify, GdkEventPayload::Motion { pointer: m, is_hint: false }, WidgetEventKind::Motion);
        }
        if matches!(kind, GdkEventType::TouchBegin | GdkEventType::TouchEnd) && !self.is_destroyed() {
            let mut p = pointer.clone();
            if kind == GdkEventType::TouchEnd { p.state |= crate::gdk_event::GDK_BUTTON1_MASK; }
            let (k, s) = if kind == GdkEventType::TouchBegin {
                (GdkEventType::ButtonPress, WidgetEventKind::ButtonPress)
            } else {
                (GdkEventType::ButtonRelease, WidgetEventKind::ButtonRelease)
            };
            synth(k, GdkEventPayload::Button { pointer: p, button: 1 }, s);
        }
        handled
    }
}

struct WidgetAcceleratorPath {
    epoch: OwnerId,
    path: String,
    group: crate::accelerator::AcceleratorGroup,
    closure: crate::accelerator::AcceleratorClosure,
}

#[derive(Clone, Copy)]
pub(crate) enum WidgetAccelPathPhase {
    Query,
    Activate,
}

pub(crate) type WidgetAccelPathCallback = dyn Fn(WidgetAccelPathPhase) -> Result<bool, WidgetError>;

#[derive(Default)]
pub(super) struct WidgetAccelerators {
    path: RefCell<Option<WidgetAcceleratorPath>>,
    actions: RefCell<BTreeMap<String, Rc<WidgetActivationCallback>>>,
    closures: RefCell<Vec<crate::accelerator::AcceleratorClosure>>,
    changed: Signal<WidgetState>,
}

impl Drop for WidgetAccelerators {
    fn drop(&mut self) {
        for c in std::mem::take(self.closures.get_mut()) {
            if let Some(g) = c.group() { g.disconnect_silently(&c); }
        }
    }
}

impl WidgetState {
    pub fn set_accelerator_action(&self, name: &str, cb: Option<Rc<WidgetActivationCallback>>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if name.is_empty() || name == "activate"
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(unavail_err());
        }
        let mut actions = self.inner.navigation.accelerators.actions.borrow_mut();
        let retired = match cb { Some(cb) => actions.insert(name.to_owned(), cb), None => actions.remove(name) };
        drop((actions, retired));
        Ok(())
    }

    pub fn get_accel_path(&self) -> Option<String> {
        self.inner.navigation.accelerators.path.borrow().as_ref().map(|p| p.path.clone())
    }

    pub fn set_accel_path(
        &self,
        map: &crate::accelerator::AcceleratorMap,
        path: Option<&str>,
        group: Option<&crate::accelerator::AcceleratorGroup>,
    ) -> Result<(), ToolkitError> {
        self.set_accel_path_for_action(map, path, group, None)
    }

    pub(crate) fn set_accel_path_for_action(
        &self,
        map: &crate::accelerator::AcceleratorMap,
        path: Option<&str>,
        group: Option<&crate::accelerator::AcceleratorGroup>,
        callback: Option<Rc<WidgetAccelPathCallback>>,
    ) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let sig = self.activation_signal_name()?
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "widget accelerator: unsupported action"))?;
        let acc = &self.inner.navigation.accelerators;
        let map_err = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget accelerator: map: {e:?}"));
        let incoming = match path {
            None => None,
            Some(path) => {
                if !crate::accelerator::accelerator_path_valid(path) {
                    return Err(map_err(binding_err(ErrorKind::Io, "accelerator map: invalid path")));
                }
                let group = group.ok_or_else(unavail_err)?.clone();
                acc.closures.borrow_mut().retain(|c| c.group().is_some());
                map.add_entry(path, crate::accelerator::AcceleratorKey { keyval: 0, modifiers: 0 }).map_err(map_err)?;
                let (epoch, weak) = (OwnerId::new(), self.downgrade());
                let closure = crate::accelerator::AcceleratorClosure::new(move |_| {
                    weak.upgrade().is_some_and(|w| w.activate_accel_path(epoch, sig, callback.as_deref()))
                });
                Some(WidgetAcceleratorPath { epoch, path: path.to_owned(), group, closure })
            }
        };
        let connect = incoming.as_ref().map(|p| (p.path.clone(), p.group.clone(), p.closure.clone()));
        if let Some(retired) = acc.path.replace(incoming) {
            acc.closures.borrow_mut().retain(|k| k.id() != retired.closure.id());
            retired.group.disconnect(Some(&retired.closure));
        }
        if let Some((path, group, closure)) = connect {
            acc.closures.borrow_mut().push(closure.clone());
            group.connect_by_path(map, &path, &closure).map_err(map_err)?;
        }
        acc.changed.emit(self);
        Ok(())
    }

    fn activate_accel_path(&self, epoch: OwnerId, signal: &'static str, cb: Option<&WidgetAccelPathCallback>) -> bool {
        let installed = || !self.is_destroyed()
            && self.inner.navigation.accelerators.path.borrow().as_ref().is_some_and(|p| p.epoch == epoch);
        if !installed() { return false; }
        let allowed = match cb {
            Some(cb) => self.query_can_activate_accel(signal, |_| Ok(cb(WidgetAccelPathPhase::Query).unwrap_or(false))),
            None => self.can_activate_accel(signal),
        };
        if !allowed.unwrap_or(false) || !installed() || !self.activation_signal_name().is_ok_and(|c| c == Some(signal)) {
            return false;
        }
        match cb { Some(cb) => cb(WidgetAccelPathPhase::Activate), None => self.activate() }.unwrap_or(false)
    }

    pub fn list_accel_closures(&self) -> Vec<crate::accelerator::AcceleratorClosure> {
        self.inner.navigation.accelerators.closures.borrow().iter().filter(|c| c.group().is_some()).cloned().collect()
    }

    pub(super) fn clear_accelerators(&self) {
        let acc = &self.inner.navigation.accelerators;
        drop(acc.path.replace(None));
        for c in acc.closures.take() {
            if let Some(g) = c.group() { g.disconnect(Some(&c)); }
        }
    }

    pub fn connect_accel_closures_changed(&self, cb: impl Fn(&WidgetState) + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.navigation.accelerators.changed, cb)
    }
    pub fn disconnect_accel_closures_changed(&self, handler: HandlerId) -> bool {
        self.inner.navigation.accelerators.changed.disconnect(handler)
    }

    pub(crate) fn event_native_window(&self) -> Result<Option<crate::gdk_window::GdkWindow>, ToolkitError> {
        self.native_or_parent_window()
    }

    pub(crate) fn bind_event_coordinates(&self, coords: &crate::event_controller::EventCoordinates) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.event_coordinates()?.is_some_and(|c| !c.same_domain(coords)) {
            return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event"));
        }
        *self.inner.event_coordinates.borrow_mut() = Some(coords.downgrade());
        Ok(())
    }

    pub(crate) fn event_coordinates(&self) -> Result<Option<crate::event_controller::EventCoordinates>, ToolkitError> {
        let mut cur = Some(self.clone());
        while let Some(w) = cur {
            w.ensure_live()?;
            if let Some(c) = w.inner.event_coordinates.borrow().clone().and_then(|b| b.upgrade()) { return Ok(Some(c)); }
            cur = w.checked_container_parent()?;
        }
        Ok(None)
    }

    pub(super) async fn deliver_selection_event(
        &self,
        display: &crate::gdk_desktop::GdkNativeDisplay,
        kind: GdkEventType,
        selection: u32,
        target: u32,
        property: Option<u32>,
        time: u32,
        requestor: u32,
    ) -> Result<bool, ToolkitError> {
        let _body = self.capture_owning_body().map_err(|e| sel_err(ErrorKind::InvalidArgument, "widget", e))?;
        let window = self.get_window().ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Stale, "widget selection: stale"))?;
        let worker = display.worker();
        let mut atoms = crate::gdk_values::GdkAtomTable::new();
        let selection = selection_event_atom(&worker, &mut atoms, selection).await?;
        let target = selection_event_atom(&worker, &mut atoms, target).await?;
        let property = match property { Some(id) => Some(selection_event_atom(&worker, &mut atoms, id).await?), None => None };
        let requestor = crate::gdk_device::GdkDeviceWindow::new(&display.identity(), u64::from(requestor))
            .map_err(|e| sel_err(ErrorKind::Native, "native", Box::new(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: device: {e:?}")))))?;
        let event_window = WidgetSelectionContext::event_window(display, &window).await?;
        let mut event = GdkEvent::new(kind);
        event.set_window(Some(event_window)).map_err(|e| sel_err(ErrorKind::InvalidArgument, "event", e))?;
        event.set_payload(GdkEventPayload::Selection {
            selection: Some(selection), target: Some(target), property, time, requestor: Some(requestor),
        }).map_err(|e| sel_err(ErrorKind::InvalidArgument, "event", e))?;
        Ok(self.emit_event(&event, true))
    }

    pub fn selection_request_event_default(&self, event: &WidgetEvent) -> bool {
        let GdkEventPayload::Selection { selection: Some(sel), target: Some(tgt), property, time, requestor: Some(req) } = event.event.payload()
        else { return false };
        let Some(window) = self.get_window() else { return false };
        let Some(display) = window.native_display().native_desktop() else { return false };
        let context = self.inner.selection.contexts.borrow().iter().find(|c| {
            c.selection_owner(&display.identity(), sel).and_then(|o| o.widget).is_some_and(|o| o.shares_state_with(self))
        }).cloned();
        let (Some(ctx), Ok(req_win), Some(rt)) = (context, u32::try_from(req.native_id()), self.current_event_runtime().ok().flatten())
        else { return false };
        let (widget, names, time) = (self.clone(), (sel.clone(), tgt.clone(), property.clone()), *time);
        rt.context().spawn_local(async move {
            let worker = display.worker();
            let (sel, tgt, prop) = names;
            let res: Result<_, ToolkitError> = async {
                let property = match prop { Some(p) => Some(intern_id(&worker, p.as_str()).await?), None => None };
                Ok(crate::x11::X11SelectionRequestEvent {
                    time_ms: time, owner_window: window.native_window().id(), requestor_window: req_win,
                    selection: intern_id(&worker, sel.as_str()).await?,
                    target: intern_id(&worker, tgt.as_str()).await?, property,
                })
            }.await;
            if let Ok(req) = res { let _ = ctx.serve_request(&widget, &display, req).await; }
        });
        true
    }

    pub fn selection_notify_event_default(&self, event: &WidgetEvent) -> bool {
        let GdkEventPayload::Selection { selection: Some(sel), target: Some(tgt), property, time, requestor: Some(req) } = event.event.payload()
        else { return false };
        if self.pending_retrieval_selection().is_none_or(|p| p.name() != sel.as_str()) { return false; }
        let Some(display) = self.get_window().and_then(|w| w.native_display().native_desktop()) else { return false };
        let (Some(rt), Ok(req_win)) = (self.current_event_runtime().ok().flatten(), u32::try_from(req.native_id()))
        else { return false };
        let (widget, names, time) = (self.clone(), (sel.clone(), tgt.clone(), property.is_some()), *time);
        rt.context().spawn_local(async move {
            let worker = display.worker();
            let (sel, tgt, answered) = names;
            let res: Result<_, ToolkitError> = async {
                let prop = super::dnd::selection_intern(&worker, super::dnd::SELECTION_PROPERTY).await?;
                let incr = super::dnd::selection_intern(&worker, super::dnd::SELECTION_INCR).await?;
                let reply = crate::x11::X11SelectionNotifyEvent {
                    time_ms: time, requestor_window: req_win,
                    selection: intern_id(&worker, sel.as_str()).await?,
                    target: intern_id(&worker, tgt.as_str()).await?,
                    property: answered.then_some(prop.id()),
                };
                Ok((reply, prop, incr))
            }.await;
            if let Ok((reply, prop, incr)) = res { widget.receive_selection_notify(&display, reply, prop, incr).await; }
        });
        true
    }
}

async fn selection_event_atom(
    worker: &crate::x11_worker::X11Worker,
    atoms: &mut crate::gdk_values::GdkAtomTable,
    id: u32,
) -> Result<crate::gdk_values::GdkAtom, ToolkitError> {
    let name = super::dnd::selection_atom_name(worker, id).await?;
    atoms.intern(name.name(), false)
        .map_err(|_| ToolkitError::new(ErrorDomain::Io, ErrorKind::Io, "widget selection: invalid selection"))
}

async fn intern_id(worker: &crate::x11_worker::X11Worker, name: &str) -> Result<u32, ToolkitError> {
    Ok(super::dnd::selection_intern(worker, name).await?.id())
}

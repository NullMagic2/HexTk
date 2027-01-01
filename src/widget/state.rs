//! Module: hex_toolkit::widget::state
//! Purpose: WidgetState flags, sensitivity, visibility, opacity and child visibility.
//! Provenance: GTK3.24.52 gtkwidget (LGPL-2.0-or-later) / GLib 2.84 gsignal (LGPL-2.1-or-later).

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

fn unavail_err() -> WidgetError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}

fn opacity_err(kind: ErrorKind, label: &str, err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, kind, format!("widget opacity: {label}: {err:?}"))
}

impl WidgetState {
    pub(crate) fn queue_focus_draw(&self) -> Result<(), WidgetError> {
        self.inner.class.queue_focus_draw(self)
    }

    pub fn is_visible(&self) -> bool { self.inner.visible.get() }
    pub fn is_child_visible(&self) -> bool { self.inner.child_visible.get() }
    pub fn is_sensitive(&self) -> bool { self.inner.sensitive.get() }
    pub fn no_show_all(&self) -> bool { self.inner.no_show_all.get() }

    pub fn set_child_visible(&self, visible: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if self.is_toplevel() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: toplevel parent"));
        }
        match self.commit_child_visible(visible) {
            Some(change) => self.emit_child_visible_change(change),
            None => self.reconcile_visibility(false),
        }
        Ok(())
    }

    fn commit_child_visible(&self, visible: bool) -> Option<PropertyChange<bool>> {
        let previous = self.inner.child_visible.replace(visible);
        (previous != visible).then_some(PropertyChange { previous, current: visible })
    }

    pub(crate) fn commit_child_visible_for_parent(
        &self,
        owner: OwnerId,
        visible: bool,
    ) -> Result<Option<PropertyChange<bool>>, WidgetError> {
        self.ensure_live()?;
        if !self.inner.container_parent.borrow().as_ref().is_some_and(|c| c.owner == owner) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: parent mismatch"));
        }
        Ok(self.commit_child_visible(visible))
    }

    pub(crate) fn emit_child_visible_change(&self, change: PropertyChange<bool>) {
        self.reconcile_visibility(false);
        self.inner.changed.emit(&WidgetChange::ChildVisible(change));
    }

    pub(crate) fn checked_container_parent(&self) -> Result<Option<Self>, WidgetError> {
        let weak = self.inner.container_parent.borrow().as_ref().map(|c| c.parent.clone());
        match weak {
            None => Ok(None),
            Some(weak) => weak.upgrade().map(Some).ok_or_else(unavail_err),
        }
    }

    pub(super) fn check_ancestry(&self, visibility: bool, sensitivity: bool) -> Result<(), WidgetError> {
        self.check_ancestry_with_retained(visibility, sensitivity, false)
    }

    pub(super) fn check_ancestry_with_retained(
        &self,
        visibility: bool,
        sensitivity: bool,
        retained: bool,
    ) -> Result<(), WidgetError> {
        let mut current = Some(self.clone());
        while let Some(widget) = current {
            if !retained { widget.ensure_live()?; }
            if visibility && (!widget.is_visible() || !widget.is_child_visible()) {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: hidden"));
            }
            if sensitivity
                && (!widget.is_sensitive()
                    || widget.get_state_flags().contains(WidgetStateFlags::INSENSITIVE)
                    || !widget.bound_action_enabled())
            {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: insensitive"));
            }
            current = widget.checked_container_parent()?;
        }
        Ok(())
    }

    pub fn is_effectively_visible(&self) -> bool { self.check_ancestry(true, false).is_ok() }
    pub fn is_effectively_sensitive(&self) -> bool { self.check_ancestry(false, true).is_ok() }

    pub fn set_no_show_all(&self, excluded: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let previous = self.inner.no_show_all.replace(excluded);
        if previous != excluded {
            self.notify_property("no-show-all");
            self.inner.no_show_all_changed.emit(&PropertyChange { previous, current: excluded });
        }
        Ok(())
    }

    pub fn show_all(&self) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if self.no_show_all() || self.dispatch_show_all_override()? {
            return Ok(());
        }
        self.show_all_default()
    }

    pub fn show_all_default(&self) -> Result<(), WidgetError> {
        match self.capture_owned_body()? {
            Some(body) => body.show_all_default(),
            None => self.show(),
        }
    }

    pub(crate) fn dispatch_show_all_override(&self) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        self.inner.class.show_all(self)
    }

    pub fn connect_no_show_all_changed(
        &self,
        callback: impl Fn(&PropertyChange<bool>) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.no_show_all_changed.connect(callback))
    }

    pub fn disconnect_no_show_all_changed(&self, id: HandlerId) -> bool {
        self.inner.no_show_all_changed.disconnect(id)
    }

    pub(super) fn commit_visibility(&self, visible: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let previous = self.inner.visible.replace(visible);
        if previous == visible { return Ok(()); }
        if !self.is_toplevel() {
            self.reconcile_visibility(true);
        }
        self.inner.changed.emit(&WidgetChange::Visible(PropertyChange { previous, current: visible }));
        Ok(())
    }

    pub fn set_sensitive(&self, sensitive: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let previous = self.is_sensitive();
        if previous == sensitive { return Ok(()); }
        let propagate = self.checked_container_parent()?
            .is_none_or(|p| !p.get_state_flags().contains(WidgetStateFlags::INSENSITIVE));
        let subtree = propagate.then(|| self.subtree()).transpose()?;
        self.inner.sensitive.set(sensitive);
        let ins = WidgetStateFlags::INSENSITIVE.0;
        let outcome = match subtree {
            Some(nodes) if sensitive => self.propagate_state(&nodes, 0, ins),
            Some(nodes) => self.propagate_state(&nodes, ins, 0),
            None => Ok(()),
        };
        if !self.is_destroyed() {
            self.inner.changed.emit(&WidgetChange::Sensitive(PropertyChange { previous, current: sensitive }));
        }
        outcome
    }

    pub fn set_visible(&self, visible: bool) -> Result<(), WidgetError> { self.change_visibility(visible) }
    pub fn show(&self) -> Result<(), WidgetError> { self.change_visibility(true) }
    pub fn hide(&self) -> Result<(), WidgetError> { self.change_visibility(false) }

    // A window hosts popovers above its content. They do not reserve space in
    // its layout. Native windows expose the underlying area when unmapped.
    fn queue_visibility_change(&self, showing: bool) -> Result<(), WidgetError> {
        let Some(parent) = self.checked_container_parent()? else { return Ok(()); };
        if let Some(win) = parent.inner.window_body.borrow().as_ref().and_then(|w| w.upgrade())
            && win.has_popover(self)
        {
            if !showing && parent.in_raster_toplevel() {
                let r = self.clip();
                parent.queue_draw_area(r.x, r.y, r.width, r.height)?;
            }
            return Ok(());
        }
        parent.queue_resize()?;
        if showing && self.expansion_affects_parent() { parent.queue_compute_expand()?; }
        Ok(())
    }

    fn change_visibility(&self, visible: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if self.is_visible() == visible { return Ok(()); }
        let _body = self.inner.navigation.bodies.borrow().iter().find_map(WeakOwnedWidget::upgrade);
        if visible {
            self.queue_visibility_change(true)?;
        } else {
            self.clear_window_focus_and_default()?;
            if self.expansion_affects_parent() { self.queue_compute_expand()?; }
        }
        let kind = if visible {
            self.inner.class.show(self)?;
            WidgetLifecycleKind::Show
        } else {
            self.inner.class.hide(self)?;
            WidgetLifecycleKind::Hide
        };
        self.emit_lifecycle(kind, true);
        self.notify_property("visible");
        if self.is_destroyed() { return Ok(()); }
        if !visible {
            self.queue_visibility_change(false)?;
            self.queue_layout_request(false)?;
        }
        self.synchronize_tick_clock()?;
        if visible && self.inner.frame.retain_revision.get().is_some()
            && let Some(clock) = self.bound_frame_clock()?
        {
            clock.flush_input_frame().map_err(|_| unavail_err())?;
        }
        if self.is_visible() && self.inner.styling.pending_update.get().is_some() {
            self.request_widget_phase(crate::frame_pacing::GdkFramePhase::Layout)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetStateFlags(pub(super) u32);

impl WidgetStateFlags {
    pub const NORMAL: Self = Self(0);
    pub const ACTIVE: Self = Self(1 << 0);
    pub const PRELIGHT: Self = Self(1 << 1);
    pub const SELECTED: Self = Self(1 << 2);
    pub const INSENSITIVE: Self = Self(1 << 3);
    pub const INCONSISTENT: Self = Self(1 << 4);
    pub const FOCUSED: Self = Self(1 << 5);
    pub const BACKDROP: Self = Self(1 << 6);
    pub const DIR_LTR: Self = Self(1 << 7);
    pub const DIR_RTL: Self = Self(1 << 8);
    pub const LINK: Self = Self(1 << 9);
    pub const VISITED: Self = Self(1 << 10);
    pub const CHECKED: Self = Self(1 << 11);
    pub const DROP_ACTIVE: Self = Self(1 << 12);
    const MASK: u32 = (1 << 13) - 1;

    pub fn from_bits(bits: u32) -> Result<Self, WidgetError> {
        (bits & !Self::MASK == 0).then_some(Self(bits)).ok_or_else(unavail_err)
    }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, flag: Self) -> bool { self.0 & flag.0 == flag.0 }
}

#[derive(Clone)]
pub struct WidgetStateFlagsChange {
    pub widget: WidgetState,
    pub previous: WidgetStateFlags,
    pub current: WidgetStateFlags,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WidgetLegacyState {
    #[default]
    Normal,
    Active,
    Prelight,
    Selected,
    Insensitive,
    Inconsistent,
    Focused,
}

pub(super) const WIDGET_PROPAGATED_STATE_MASK: u32 =
    WidgetStateFlags::INSENSITIVE.0 | WidgetStateFlags::BACKDROP.0;

pub(super) struct WidgetSubtreeNode {
    pub(super) widget: WidgetState,
    pub(super) parent: Option<usize>,
}

impl WidgetState {
    pub fn get_app_paintable(&self) -> bool { self.inner.frame.app_paintable.get() }
    pub fn get_double_buffered(&self) -> bool { self.inner.frame.double_buffered.get() }
    pub fn get_opacity(&self) -> f64 { f64::from(self.inner.frame.opacity.get()) / WIDGET_OPACITY_CHANNEL_MAX }
    pub fn get_effective_opacity(&self) -> f64 { f64::from(self.inner.frame.effective_alpha.get()) / WIDGET_OPACITY_CHANNEL_MAX }
    pub fn get_state_flags(&self) -> WidgetStateFlags { self.inner.frame.flags.get() }
    pub fn get_state(&self) -> WidgetLegacyState { Self::legacy_state(self.get_state_flags()) }

    pub fn set_app_paintable(&self, value: bool) -> Result<(), WidgetError> {
        if self.inner.frame.app_paintable.replace(value) == value { return Ok(()); }
        let redraw = if self.is_visible() && self.get_mapped() { self.queue_draw() } else { Ok(()) };
        self.notify_property("app-paintable");
        redraw
    }

    pub fn set_double_buffered(&self, value: bool) -> Result<(), WidgetError> {
        if self.inner.frame.double_buffered.replace(value) != value {
            self.notify_property("double-buffered");
        }
        Ok(())
    }

    pub fn set_opacity(&self, value: f64) {
        if self.is_destroyed() { return; }
        let value = (clamp_unit_f64(value) * WIDGET_OPACITY_CHANNEL_MAX).round() as u8;
        if self.inner.frame.opacity.replace(value) == value { return; }
        let result = self.refresh_css_opacity();
        self.notify_property("opacity");
        if let Err(error) = result {
            self.inner.styling.error.replace(Some(error));
        }
    }

    pub(super) fn commit_effective_opacity(&self, css_opacity: f64) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        if !css_opacity.is_finite() { return Err(unavail_err()); }
        let alpha = (f64::from(self.inner.frame.opacity.get()) * css_opacity.clamp(0.0, 1.0)).round() as u8;
        let changed = self.inner.frame.effective_alpha.replace(alpha) != alpha;
        if changed && self.get_realized() {
            self.queue_native_opacity();
            self.queue_draw()?;
        }
        Ok(changed)
    }

    pub(super) fn refresh_css_opacity(&self) -> Result<bool, ToolkitError> {
        let style = self.get_style_context()?;
        let opacity = if style.may_use_css_opacity() { style.capture()?.opacity() } else { 1.0 };
        Ok(self.commit_effective_opacity(opacity)?)
    }

    pub fn set_redraw_on_allocate(&self, value: bool) -> Result<(), WidgetError> {
        self.ensure_live()?;
        self.inner.frame.redraw_on_allocate.set(value);
        Ok(())
    }

    fn legacy_state(flags: WidgetStateFlags) -> WidgetLegacyState {
        for (flag, state) in [
            (WidgetStateFlags::INSENSITIVE, WidgetLegacyState::Insensitive),
            (WidgetStateFlags::ACTIVE, WidgetLegacyState::Active),
            (WidgetStateFlags::SELECTED, WidgetLegacyState::Selected),
            (WidgetStateFlags::PRELIGHT, WidgetLegacyState::Prelight),
        ] {
            if flags.contains(flag) { return state; }
        }
        WidgetLegacyState::Normal
    }

    pub fn set_state_flags(&self, flags: WidgetStateFlags, clear: bool) -> Result<(), WidgetError> {
        let current = self.get_state_flags();
        if (!clear && current.contains(flags)) || (clear && current == flags) { return Ok(()); }
        let allowed = WidgetStateFlags::MASK & !(WidgetStateFlags::DIR_LTR.0 | WidgetStateFlags::DIR_RTL.0);
        self.update_state_flags(flags.0 & allowed, if clear { current.0 & !flags.0 & allowed } else { 0 })
    }

    pub fn unset_state_flags(&self, flags: WidgetStateFlags) -> Result<(), WidgetError> {
        if self.get_state_flags().0 & flags.0 == 0 { return Ok(()); }
        self.update_state_flags(0, flags.0)
    }

    fn update_state_flags(&self, set: u32, unset: u32) -> Result<(), WidgetError> {
        let ins = WidgetStateFlags::INSENSITIVE;
        let current = self.get_state_flags();
        if current.contains(ins) && unset & ins.0 != 0 {
            self.set_sensitive(true)?;
        } else if !current.contains(ins) && set & ins.0 != 0 {
            self.set_sensitive(false)?;
        }
        let (set, unset) = (set & !ins.0, unset & !ins.0);
        if set == 0 && unset == 0 { return Ok(()); }
        if (set | unset) & WidgetStateFlags::BACKDROP.0 == 0 {
            return self.update_local_state_flags(self.get_state_flags(), set, unset);
        }
        self.ensure_live()?;
        self.propagate_state_flags(set, unset)
    }

    pub(super) fn update_local_state_flags(
        &self,
        previous: WidgetStateFlags,
        set: u32,
        unset: u32,
    ) -> Result<(), WidgetError> {
        self.inner.frame.flags.set(WidgetStateFlags((self.inner.frame.flags.get().0 | set) & !unset));
        self.publish_state_flags_with_retained(previous, true)
    }

    pub fn set_state(&self, state: WidgetLegacyState) -> Result<(), WidgetError> {
        let flag = match state {
            WidgetLegacyState::Normal => WidgetStateFlags::NORMAL,
            WidgetLegacyState::Active => WidgetStateFlags::ACTIVE,
            WidgetLegacyState::Prelight => WidgetStateFlags::PRELIGHT,
            WidgetLegacyState::Selected => WidgetStateFlags::SELECTED,
            WidgetLegacyState::Insensitive => WidgetStateFlags::INSENSITIVE,
            WidgetLegacyState::Inconsistent => WidgetStateFlags::INCONSISTENT,
            WidgetLegacyState::Focused => WidgetStateFlags::FOCUSED,
        };
        self.ensure_live()?;
        if self.get_state() == state { return Ok(()); }
        let legacy = WidgetStateFlags::ACTIVE.0 | WidgetStateFlags::PRELIGHT.0 | WidgetStateFlags::SELECTED.0
            | WidgetStateFlags::INSENSITIVE.0 | WidgetStateFlags::INCONSISTENT.0 | WidgetStateFlags::FOCUSED.0;
        self.update_state_flags(flag.0, legacy & !flag.0)
    }

    pub(super) fn subtree(&self) -> Result<Vec<WidgetSubtreeNode>, WidgetError> {
        self.subtree_filtered(|_, _| Ok(true))
    }

    pub(super) fn subtree_filtered(
        &self,
        mut descend: impl FnMut(&WidgetState, Option<usize>) -> Result<bool, WidgetError>,
    ) -> Result<Vec<WidgetSubtreeNode>, WidgetError> {
        let mut nodes = Vec::new();
        let mut pending = vec![(self.clone(), None)];
        while let Some((widget, parent)) = pending.pop() {
            widget.ensure_live()?;
            let index = nodes.len();
            nodes.push(WidgetSubtreeNode { widget: widget.clone(), parent });
            if !descend(&widget, parent)? { continue; }
            let Some(body) = widget.capture_owned_body()? else { continue };
            let children = body.all_children().map_err(|_| unavail_err())?;
            for child in children.iter().rev() {
                pending.push((child.widget_state(), Some(index)));
            }
        }
        Ok(nodes)
    }

    pub(crate) async fn sync_raster_descendants(&self) -> Result<(), ToolkitError> {
        let nodes = self.subtree()?;
        for node in nodes.iter().skip(1) {
            let w = &node.widget;
            if w.is_destroyed() { continue; }
            let parent_mapped = node.parent.is_some_and(|p| nodes[p].widget.get_mapped());
            let map = parent_mapped && w.is_visible() && w.is_child_visible();
            if map && !w.get_mapped() { w.map().await?; }
            else if !map && w.get_mapped() { w.unmap().await?; }
        }
        Ok(())
    }

    pub(super) fn propagate_state_flags(&self, set: u32, unset: u32) -> Result<(), WidgetError> {
        // Hover, focus and selection belong to this widget alone.
        if (set | unset) & WIDGET_PROPAGATED_STATE_MASK == 0 {
            return self.propagate_state(&[WidgetSubtreeNode { widget: self.clone(), parent: None }], set, unset);
        }
        let nodes = self.subtree()?;
        self.propagate_state(&nodes, set, unset)
    }

    fn propagate_state(&self, nodes: &[WidgetSubtreeNode], set: u32, unset: u32) -> Result<(), WidgetError> {
        let ins = WidgetStateFlags::INSENSITIVE;
        let mut crossings = crate::event_controller::PolicyCrossingState::new(false);
        let mut changed: Vec<bool> = Vec::with_capacity(nodes.len());
        for node in nodes {
            if node.parent.is_some_and(|p| !changed[p]) {
                changed.push(false);
                continue;
            }
            let w = &node.widget;
            w.ensure_live()?;
            let previous = w.get_state_flags();
            let mask = if node.parent.is_some() { WIDGET_PROPAGATED_STATE_MASK } else { WidgetStateFlags::MASK };
            let mut flags = (previous.0 | (set & mask)) & !(unset & mask);
            if !w.is_sensitive() { flags |= ins.0; }
            w.inner.frame.flags.set(WidgetStateFlags(flags));
            if w.get_state_flags().contains(ins) && w.is_focus()
                && let Some(window) = w.containing_window()?
            {
                window.set_focus(None).map_err(|_| unavail_err())?;
            }
            let current = w.get_state_flags();
            w.publish_state_flags_with_retained(previous, false)?;
            changed.push(previous != current);
            if previous == current { continue; }
            if current.contains(ins) && let Ok(Some(group)) = w.input_window_group() {
                group.retire_unavailable_ordinary_grabs();
            }
            if previous.contains(ins) != current.contains(ins) {
                let sensitive = !current.contains(ins);
                let _ = crossings.notify_sensitivity(w, sensitive, || w.is_effectively_sensitive() == sensitive);
            }
            if current.contains(ins) {
                for controller in w.event_controllers() { let _ = controller.reset(); }
            }
        }
        Ok(())
    }

    pub(super) fn publish_state_flags_with_retained(
        &self,
        previous: WidgetStateFlags,
        retained: bool,
    ) -> Result<(), WidgetError> {
        let current = self.get_state_flags();
        if current == previous { return Ok(()); }
        let diff = previous.0 ^ current.0;
        if !self.is_destroyed() && diff != WidgetStateFlags::BACKDROP.0 {
            let redraw = if diff == WidgetStateFlags::FOCUSED.0 {
                self.queue_focus_draw()
            } else {
                self.queue_draw()
            };
            match redraw {
                Err(ref err) if err.is(ErrorKind::Destroyed) && retained => (),
                result => result?,
            }
        }
        if let Some(context) = self.inner.styling.context.borrow().clone() {
            match crate::widget_path::WidgetPathState::from_bits(current.bits()) {
                Ok(flags) => context.set_state_flags(flags),
                Err(error) => { *self.inner.styling.error.borrow_mut() = Some(ToolkitError::from(error)); }
            }
        }
        let before = Self::legacy_state(previous);
        let legacy = PropertyChange { previous: before, current: Self::legacy_state(current) };
        if retained || !self.is_destroyed() {
            self.inner.frame.state_changed.emit(&legacy);
            if retained || !self.is_destroyed() {
                self.inner.frame.state_changed_after.emit(&legacy);
            }
        }
        if self.is_destroyed() && !retained { return Ok(()); }
        let event = WidgetStateFlagsChange { widget: self.clone(), previous, current };
        self.inner.class.state_flags_changed(&event);
        self.inner.frame.flags_changed.emit(&event);
        if retained || !self.is_destroyed() {
            self.inner.frame.flags_changed_after.emit(&event);
        }
        Ok(())
    }

    pub fn connect_state_flags_changed(
        &self,
        callback: impl Fn(&WidgetStateFlagsChange) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.frame.flags_changed.connect(callback))
    }

    pub fn disconnect_state_flags_changed(&self, handler: HandlerId) -> bool {
        self.inner.frame.flags_changed.disconnect(handler)
            || self.inner.frame.flags_changed_after.disconnect(handler)
    }

    pub fn connect_state_changed(
        &self,
        callback: impl Fn(&PropertyChange<WidgetLegacyState>) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.frame.state_changed.connect(callback))
    }
}

fn cancel_native_task(task: Option<WidgetNativeTask>) -> bool {
    task.is_some_and(|t| t.context.upgrade().is_some_and(|c| c.cancel(t.id)))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WidgetOpacityRoute {
    Group,
    NativeHint,
}

#[derive(Default)]
pub(super) struct WidgetOpacityState {
    pub(super) task: RefCell<Option<WidgetNativeTask>>,
    route: RefCell<Option<(crate::gdk_window::WeakGdkWindow, WidgetOpacityRoute, Option<u8>)>>,
    hint_owner: RefCell<Option<crate::gdk_window::WeakGdkWindow>>,
}

impl WidgetOpacityState {
    pub(super) fn retire(&self) -> bool { cancel_native_task(self.task.borrow_mut().take()) }
    pub(super) fn reset(&self) {
        self.route.borrow_mut().take();
        self.retire();
    }
}

impl Drop for WidgetOpacityState {
    fn drop(&mut self) { cancel_native_task(self.task.get_mut().take()); }
}

impl WidgetState {
    pub(crate) fn native_work_context(&self) -> Result<Option<crate::context::MainContext>, WidgetError> {
        let mut current = Some(self.clone());
        while let Some(widget) = current {
            widget.ensure_live()?;
            if let Some(ctx) = widget.inner.navigation.native_context.borrow().clone() {
                return Ok(ctx.upgrade());
            }
            current = widget.checked_container_parent()?;
        }
        if let Some(runtime) = self.current_event_runtime()? {
            return Ok(Some(runtime.context()));
        }
        Ok(self.containing_window()?.as_ref().and_then(crate::window::Window::widget_work_context))
    }

    fn cached_opacity_route(&self) -> Option<(WidgetOpacityRoute, Option<u8>)> {
        if self.is_destroyed() || !self.get_realized() || !self.is_toplevel() { return None; }
        let window = self.get_window()?;
        let cached = self.inner.frame.opacity_native.route.borrow();
        let (owner, route, alpha) = cached.as_ref()?;
        let owner = owner.upgrade()?;
        (!owner.is_destroyed() && window.shares_object_with(&owner)).then_some((*route, *alpha))
    }

    pub async fn synchronize_native_opacity(&self) -> Result<(), ToolkitError> {
        self.refresh_css_opacity().map_err(|e| opacity_err(ErrorKind::Style, "style", e))?;
        self.apply_native_opacity().await
    }

    pub(super) fn queue_native_opacity(&self) {
        let alpha = self.inner.frame.effective_alpha.get();
        if self.is_destroyed()
            || !self.get_realized()
            || !self.is_toplevel()
            || self.cached_opacity_route().is_some_and(|(_, applied)| applied == Some(alpha))
        {
            return;
        }
        self.inner.frame.opacity_native.retire();
        let Ok(Some(context)) = self.native_work_context() else { return };
        let weak = self.downgrade();
        let id = context.spawn_local(async move {
            if let Some(widget) = weak.upgrade() {
                let _ = widget.apply_native_opacity().await;
            }
        });
        self.inner.frame.opacity_native.task.replace(Some(WidgetNativeTask {
            context: context.downgrade(),
            id,
        }));
    }

    async fn apply_native_opacity(&self) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(|e| opacity_err(ErrorKind::InvalidArgument, "widget", e))?;
        if !self.get_realized() || !self.is_toplevel() { return Ok(()); }
        let alpha = self.inner.frame.effective_alpha.get();
        let window = self.get_window()
            .ok_or_else(|| opacity_err(ErrorKind::InvalidArgument, "widget", unavail_err()))?;
        let state = &self.inner.frame.opacity_native;
        let owns_hint = state.hint_owner.borrow().as_ref()
            .is_some_and(|o| o.shares_state_with(&window.downgrade()));
        if alpha == u8::MAX && !owns_hint { return Ok(()); }
        let route = match self.cached_opacity_route() {
            Some((r, _)) => r,
            None => self.choose_opacity_route(&window).await?,
        };
        state.route.replace(Some((window.downgrade(), route, None)));
        let value = match route {
            WidgetOpacityRoute::Group => u8::MAX,
            WidgetOpacityRoute::NativeHint => alpha,
        };
        if value != u8::MAX || owns_hint {
            window.set_opacity(f64::from(value) / WIDGET_OPACITY_CHANNEL_MAX).await
                .map_err(|e| opacity_err(ErrorKind::Native, "native", e))?;
            state.hint_owner.replace((value != u8::MAX).then(|| window.downgrade()));
        }
        state.route.replace(Some((window.downgrade(), route, Some(alpha))));
        Ok(())
    }

    async fn choose_opacity_route(
        &self,
        window: &crate::gdk_window::GdkWindow,
    ) -> Result<WidgetOpacityRoute, ToolkitError> {
        let native = |e: crate::gdk_window::GdkWindowError| opacity_err(ErrorKind::Native, "native", e);
        let native_screen = window.get_screen().await.map_err(native)?;
        let visual = window.get_visual().await.map_err(native)?;
        let screen = match self.bound_native_screen().map_err(|e| opacity_err(ErrorKind::Native, "native", e))? {
            Some(s) => s,
            None => window.native_display().native_desktop()
                .and_then(|d| (0..d.get_n_screens()).filter_map(|i| d.get_screen(i))
                    .find(|s| s.get_root_window().id() == native_screen.root))
                .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "widget opacity: missing screen"))?,
        };
        if screen.get_display() != window.get_display()
            || screen.get_root_window().id() != native_screen.root
            || !screen.list_visuals().iter().any(|v| v.native_description() == visual)
        {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget opacity: stale"));
        }
        Ok(if screen.get_rgba_visual().is_some_and(|v| v.native_description() == visual) {
            WidgetOpacityRoute::Group
        } else {
            WidgetOpacityRoute::NativeHint
        })
    }

    pub(super) fn drawing_effective_opacity(&self, native: bool) -> Result<f64, ToolkitError> {
        match self.cached_opacity_route().map(|(r, _)| r) {
            Some(WidgetOpacityRoute::NativeHint) => Ok(1.0),
            None if native && self.is_toplevel() && self.get_realized()
                && self.inner.frame.effective_alpha.get() != u8::MAX =>
            {
                Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))
            }
            _ => Ok(self.get_effective_opacity()),
        }
    }
}

#[derive(Default)]
pub(super) struct WidgetChildVisibilityState {
    error: RefCell<Option<ToolkitError>>,
}

impl WidgetChildVisibilityState {
    pub(super) fn retire(&self) { self.error.borrow_mut().take(); }
}

impl WidgetState {
    fn reconcile_visibility(&self, visibility_changed: bool) {
        if self.is_destroyed() || self.is_toplevel() { return; }
        if !visibility_changed && !self.is_child_visible() && self.clear_window_focus_and_default().is_err() {
            return;
        }
        let Ok(parent) = self.checked_container_parent() else { return };
        let target = if visibility_changed && !self.is_visible() && self.get_mapped() {
            Some(false)
        } else {
            parent.filter(WidgetState::get_realized)
                .map(|p| p.get_mapped() && self.is_child_visible() && self.is_visible())
        };
        if let Some(map) = target.filter(|&t| t != self.get_mapped())
            && let Err(error) = self.finish_mapping(map)
        {
            self.inner.child_visibility.error.replace(Some(error));
        }
    }
}

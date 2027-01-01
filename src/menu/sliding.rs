//! SlidingController uses real MenuItems for event routing, focus and popup ownership.
//! Only the strip layout and the shared moving indicator differ from MenuBar.
use super::*;
use crate::color::{ProfiledColor, RgbProfile};
use crate::motion::{SelectorRect, SlidingSelectorController, current_motion_settings};
use crate::surface::RgbaPixel;
use crate::widget::{WidgetDraw, WidgetTickId};

const PAD: i32 = 3;
const ARROW: i32 = 19;
const DRAG_THRESHOLD: f64 = 8.0;

#[derive(Clone, Copy, Default)]
struct Wheel {
    source: Option<u16>,
    horizontal: bool,
    time: u32,
    emitted: i32,
    remainder: f64,
}

impl Wheel {
    fn discrete(
        mut self,
        source: Option<u16>,
        time: u32,
        direction: crate::gdk_event::GdkScrollDirection,
        emulated: bool,
    ) -> (Self, i32) {
        use crate::gdk_event::GdkScrollDirection as D;
        let horizontal = matches!(direction, D::Left | D::Right);
        let step = if matches!(direction, D::Left | D::Up) {
            -1
        } else {
            1
        };
        if emulated
            && self.time == time
            && self.source == source
            && self.horizontal == horizontal
            && self.emitted.signum() == step
        {
            self.emitted -= step;
            return (self, 0);
        }
        (Self::default(), step)
    }

    fn accumulate(self, source: Option<u16>, time: u32, x: f64, y: f64) -> (Self, i32) {
        let horizontal = x.abs() > y.abs();
        let delta = if horizontal { x } else { y };
        if !delta.is_finite() || delta == 0. {
            return (Self::default(), 0);
        }
        let mut total = delta;
        if source == self.source
            && horizontal == self.horizontal
            && time.wrapping_sub(self.time) < 250
            && delta.signum() == self.remainder.signum()
        {
            total += self.remainder;
        }
        if (total - total.round()).abs() < 1e-6 {
            total = total.round();
        }
        let next = Self {
            source,
            horizontal,
            emitted: total as i32,
            time,
            remainder: total.fract(),
        };
        (next, next.emitted.clamp(-5, 5))
    }
}

/// A horizontal selector or command strip. Stack instances in a vertical WidgetBox.
/// Only segments with a populated submenu have a disclosure chevron.
#[derive(Clone)]
pub struct SlidingController(MenuBar);

pub(super) struct State {
    persistent: bool,
    wheel_enabled: Cell<bool>,
    selected: Cell<Option<MenuItemId>>,
    hover: Cell<Option<MenuItemId>>,
    pressed: Cell<Option<(MenuItemId, f64, f64, usize)>>,
    dragging: Cell<bool>,
    wheel: Cell<Wheel>,
    pending: Cell<Option<MenuItemId>>,
    motion: Cell<SlidingSelectorController>,
    tick: Cell<Option<WidgetTickId>>,
    changed: Signal<MenuItem>,
}

impl MenuBar {
    pub(super) fn slider(&self) -> Option<SlidingController> {
        self.0
            .sliding
            .as_ref()
            .map(|_| SlidingController(self.clone()))
    }
}

impl MenuShell {
    pub(super) fn slider(&self) -> Option<SlidingController> {
        self.as_menu_bar().and_then(|b| b.slider())
    }

    // Submenus live in separate windows. Propagate content changes to the heading
    // so adding or removing the last real command changes its arrow and hit state.
    pub(super) fn refresh_slider(&self) {
        if self.widget().is_destroyed() || self.widget().is_in_destruction() {
            return;
        }
        if let Some(slider) = self.slider() {
            slider.reconcile();
        } else if let Some(item) = self.as_menu().and_then(|m| m.attached_item())
            && let Some(slider) = item.parent_shell().and_then(|s| s.slider())
        {
            if !has_menu(&item) && item.is_selected() {
                let _ = slider.shell().cancel();
            }
            slider.reconcile();
            let _ = slider.widget().queue_resize_and_draw();
        }
    }
}

pub(super) fn has_menu(item: &MenuItem) -> bool {
    item.get_submenu().is_some_and(|m| {
        m.shell()
            .items()
            .iter()
            .any(|i| !i.is_separator_item() && visible(i))
    })
}

fn visible(item: &MenuItem) -> bool {
    item.widget().is_visible() && item.widget().is_child_visible()
}

impl WidgetObject for SlidingController {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.0.show_all_children()
    }
}

impl SlidingController {
    /// Persistent selection. The first enabled segment is selected initially.
    pub fn new(env: &MenuEnvironment) -> Self {
        Self::build(env, true)
    }
    /// Transient commands and dropdowns. Activating a command never pins it.
    pub fn menu_bar(env: &MenuEnvironment) -> Self {
        Self::build(env, false)
    }

    fn build(env: &MenuEnvironment, persistent: bool) -> Self {
        let state = State {
            persistent,
            wheel_enabled: Cell::new(persistent),
            selected: Cell::new(None),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            dragging: Cell::new(false),
            wheel: Cell::new(Wheel::default()),
            pending: Cell::new(None),
            motion: Cell::new(SlidingSelectorController::new_1d(0, 1.)),
            tick: Cell::new(None),
            changed: Signal::new(),
        };
        let bar = MenuBar::build(env, Some(Box::new(state)));
        bar.widget().set_can_focus(true).expect("fresh menu bar");
        Self(bar)
    }
    pub(super) fn from_inner(inner: Rc<MenuBarInner>) -> Option<Self> {
        MenuBar(inner).slider()
    }
    fn state(&self) -> &State {
        self.0.0.sliding.as_deref().expect("sliding bar")
    }
    pub(super) fn bar(&self) -> &MenuBar {
        &self.0
    }
    pub fn widget(&self) -> WidgetState {
        self.0.widget()
    }
    pub fn shell(&self) -> MenuShell {
        self.0.shell()
    }

    /// The returned item supports regular MenuItem actions, sensitivity and submenus.
    pub fn append(&self, label: &str) -> Result<MenuItem, ToolkitError> {
        let item = MenuItem::new_with_label(label)?;
        item.widget().show_all()?;
        self.shell().append(&item)?;
        Ok(item)
    }
    pub fn append_menu(&self, label: &str, menu: &Menu) -> Result<MenuItem, ToolkitError> {
        let item = MenuItem::new_with_label(label)?;
        item.set_submenu(Some(menu))?;
        item.widget().show_all()?;
        self.shell().append(&item)?;
        Ok(item)
    }
    pub fn selected(&self) -> Option<MenuItem> {
        self.shell()
            .items()
            .into_iter()
            .find(|i| Some(i.id()) == self.state().selected.get())
    }
    pub fn select(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        if !self.shell().contains(item) {
            return Err(foreign_err());
        }
        if !self.state().persistent || !item.is_selectable() {
            return Err(prop_err());
        }
        self.commit(Some(item))
    }

    pub fn set_wheel_selection_enabled(&self, enabled: bool) {
        let s = self.state();
        if s.wheel_enabled.replace(enabled) == enabled || enabled {
            return;
        }
        s.wheel.set(Wheel::default());
        if s.pending.take().is_some() {
            let _ = self.retarget(false);
        }
    }
    pub fn wheel_selection_enabled(&self) -> bool {
        self.state().wheel_enabled.get()
    }

    pub fn connect_changed(&self, cb: impl Fn(&MenuItem) + 'static) -> HandlerId {
        self.state().changed.connect(cb)
    }
    pub fn disconnect_changed(&self, id: HandlerId) -> bool {
        self.state().changed.disconnect(id)
    }

    fn items(&self) -> Vec<MenuItem> {
        self.shell().items().into_iter().filter(visible).collect()
    }
    fn rtl(&self) -> bool {
        self.widget().direction() == WidgetLayoutDirection::RightToLeft
    }

    fn reconcile(&self) {
        let s = self.state();
        let items = self.items();
        let enabled = |id| {
            items
                .iter()
                .any(|i| Some(i.id()) == id && i.is_selectable())
        };
        let mut changed = false;
        if s.pending.get().is_some() && !enabled(s.pending.get()) {
            s.pending.set(None);
            changed = true;
        }
        if s.hover.get().is_some() && !enabled(s.hover.get()) {
            s.hover.set(None);
            changed = true;
        }
        if let Some((id, _, _, _)) = s.pressed.get()
            && !enabled(Some(id))
        {
            s.pressed.set(None);
            s.dragging.set(false);
            changed = true;
        }
        if s.persistent
            && !items
                .iter()
                .any(|i| Some(i.id()) == s.selected.get() && i.is_selectable())
        {
            let first = items
                .iter()
                .find(|i| i.is_selectable() && i.get_submenu().is_none())
                .or_else(|| items.iter().find(|i| i.is_selectable()));
            let _ = self.commit(first);
            return;
        }
        let target_index = self.target().and_then(|id| items.iter().position(|i| i.id() == id));
        let motion_mismatch = match target_index {
            Some(index) => !s.dragging.get() && index != s.motion.get().target_index(),
            None => s.tick.get().is_some(),
        };
        if changed || motion_mismatch {
            let _ = self.retarget(false);
        }
    }

    pub(super) fn retire(&self) {
        self.state().changed.disconnect_all();
        if let Some(tick) = self.state().tick.take() {
            self.widget().remove_tick_callback(tick);
        }
    }

    pub(super) fn activated(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        if self.state().persistent && item.get_submenu().is_none() {
            self.select(item)?
        }
        Ok(())
    }

    fn commit(&self, item: Option<&MenuItem>) -> Result<(), ToolkitError> {
        let s = self.state();
        let id = item.map(MenuItem::id);
        let had_pending = s.pending.take().is_some();
        let had_drag = s.dragging.replace(false);
        let changed = s.selected.replace(id) != id;
        if !s.persistent || s.hover.get() == id {
            s.hover.set(None);
        }
        let needs_snap = item.is_some_and(|it| {
            self.items()
                .iter()
                .position(|i| i.id() == it.id())
                .is_some_and(|idx| (s.motion.get().position() - idx as f32).abs() > 1e-4)
        });
        if changed || had_pending || had_drag || needs_snap {
            self.retarget(false)?;
        }
        if changed && let Some(item) = item {
            s.changed.emit(item);
        }
        Ok(())
    }

    fn commit_pending(&self) -> Result<(), ToolkitError> {
        if let Some(id) = self.state().pending.take() {
            if let Some(item) = self
                .items()
                .iter()
                .find(|i| i.id() == id && i.is_selectable() && i.get_submenu().is_none())
            {
                self.commit(Some(item))?;
            } else {
                self.retarget(false)?;
            }
        }
        Ok(())
    }

    fn queue_items_draw(&self, ids: [Option<MenuItemId>; 2]) -> Result<(), ToolkitError> {
        let a = self.widget().allocation();
        if a.width <= 0 || a.height <= 0 {
            return Ok(());
        }
        let items = self.items();
        let mut bounds: Option<(i32, i32)> = None;
        for id in ids.into_iter().flatten() {
            if let Some(item) = items.iter().find(|i| i.id() == id) {
                let r = item.widget().allocation();
                if r.width > 0 {
                    let x0 = (r.x - a.x - 2).max(0);
                    let x1 = (r.x - a.x + r.width + 2).min(a.width);
                    bounds = Some(match bounds {
                        Some((b0, b1)) => (b0.min(x0), b1.max(x1)),
                        None => (x0, x1),
                    });
                }
            }
        }
        if let Some((x0, x1)) = bounds && x1 > x0 {
            self.widget().queue_draw_area(x0, 0, x1 - x0, a.height)?;
        }
        Ok(())
    }

    fn queue_pill_span_draw(&self, from: f32, to: f32) -> Result<(), ToolkitError> {
        let a = self.widget().allocation();
        let count = self.items().len();
        if count == 0 || a.width <= 2 * PAD || a.height <= 0 {
            return Ok(());
        }
        let inner = (a.width - 2 * PAD) as f32;
        let cell = inner / count as f32;
        let to_x = |pos: f32| {
            let p = pos.clamp(0., (count - 1) as f32);
            let slot = if self.rtl() { (count - 1) as f32 - p } else { p };
            PAD + (slot * cell).round() as i32
        };
        let x0 = (to_x(from).min(to_x(to)) - 2).max(0);
        let x1 = (to_x(from).max(to_x(to)) + cell.ceil() as i32 + 3).min(a.width);
        if x1 > x0 {
            self.widget().queue_draw_area(x0, 0, x1 - x0, a.height)?;
        }
        Ok(())
    }

    pub(super) fn highlight(&self, id: Option<MenuItemId>) -> Result<(), ToolkitError> {
        let s = self.state();
        if s.pending.get().is_some() || s.dragging.get() {
            return Ok(());
        }
        let prev_target = self.target();
        let prev = s.hover.replace(id);
        let next_target = self.target();
        let target_idx = next_target.and_then(|t| self.items().iter().position(|i| i.id() == t));
        let motion_mismatch = target_idx.is_some_and(|idx| idx != s.motion.get().target_index());
        if prev_target != next_target || motion_mismatch {
            self.retarget(false)?;
        } else if prev != id
            && (!s.persistent
                || prev.filter(|&x| Some(x) != next_target)
                    != id.filter(|&x| Some(x) != next_target))
        {
            self.queue_items_draw([prev, id])?;
        }
        Ok(())
    }

    fn target(&self) -> Option<MenuItemId> {
        let s = self.state();
        if s.persistent {
            s.pending
                .get()
                .or_else(|| self.shell().is_active().then(|| s.hover.get()).flatten())
                .or(s.selected.get())
        } else {
            s.pending.get().or(s.hover.get()).or(s.selected.get())
        }
    }

    fn retarget(&self, wheel: bool) -> Result<(), ToolkitError> {
        let s = self.state();
        let widget = self.widget();
        let Some(index) = self
            .items()
            .iter()
            .position(|i| Some(i.id()) == self.target())
        else {
            if let Some(id) = s.tick.take() {
                widget.remove_tick_callback(id);
            }
            return Ok(widget.queue_draw()?);
        };
        let mut motion = s.motion.get();
        let settings = current_motion_settings();
        let displaced = (motion.position() - index as f32).abs() > 1e-4;
        if !widget.get_mapped() || !settings.effective_motion_enabled() {
            motion = SlidingSelectorController::new_1d(index, 1.);
        } else if index != motion.target_index() || (displaced && !motion.needs_frame()) {
            if wheel {
                motion.retarget_wheel_1d(index, 1., &settings)
            } else {
                motion.select_1d(index, 1., &settings)
            }
        }
        s.motion.set(motion);
        if !motion.needs_frame() {
            if let Some(id) = s.tick.take() {
                widget.remove_tick_callback(id);
            }
        } else if s.tick.get().is_none() {
            let weak = Rc::downgrade(&self.0.0);
            let last = Cell::new(None);
            let id = widget.add_tick_callback(move |ev| {
                let Some(slider) = weak.upgrade().and_then(Self::from_inner) else {
                    return false;
                };
                let now = ev.clock.get_frame_time().unwrap_or_default();
                let dt = last
                    .replace(Some(now))
                    .map_or(0., |prev| ((now - prev).clamp(0, 50_000) as f32 / 1000.).min(24.));
                slider.advance(dt)
            })?;
            s.tick.set(Some(id));
        }
        Ok(widget.queue_draw()?)
    }

    fn advance(&self, dt: f32) -> bool {
        let s = self.state();
        let mut motion = s.motion.get();
        let prev_pos = motion.position();
        let running = self.widget().get_mapped() && motion.step(dt, &current_motion_settings());
        if !running {
            motion = SlidingSelectorController::new_1d(motion.target_index(), 1.);
            s.tick.set(None);
        }
        s.motion.set(motion);
        let _ = self.queue_pill_span_draw(prev_pos, motion.position());
        if let Some(id) = s.pending.get()
            && motion.committed_index() == motion.target_index()
        {
            s.pending.set(None);
            if let Some(item) = self
                .items()
                .iter()
                .find(|i| i.id() == id && i.is_selectable())
            {
                let _ = self.commit(Some(item));
            }
        }
        running
    }

    fn scroll(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let s = self.state();
        if !s.persistent || !s.wheel_enabled.get() || s.pressed.get().is_some() {
            return Ok(false);
        }
        let source = event
            .get_source_device()
            .and_then(|d| d.get_native_input_id())
            .map(|id| id.value());
        let time = event.get_time();
        let prev = s.wheel.get();
        let (wheel, step) = if let Some(d) = event.get_scroll_deltas() {
            prev.accumulate(source, time, d.x, d.y)
        } else if let Some(direction) = event.get_scroll_direction() {
            prev.discrete(source, time, direction, event.get_pointer_emulated())
        } else {
            return Ok(false);
        };
        s.wheel.set(wheel);
        if step == 0 {
            return Ok(true);
        }
        let items: Vec<_> = self
            .items()
            .into_iter()
            .filter(|i| i.is_selectable() && i.get_submenu().is_none())
            .collect();
        let Some(index) = items
            .iter()
            .position(|i| Some(i.id()) == s.pending.get().or(s.selected.get()))
        else {
            return Ok(false);
        };
        let next = index
            .saturating_add_signed(step as isize)
            .min(items.len() - 1);
        if next != index {
            s.pending.set(Some(items[next].id()));
            s.hover.set(None);
            self.retarget(true)?;
            if !s.motion.get().needs_frame() {
                self.commit(Some(&items[next]))?
            }
        }
        Ok(true)
    }

    fn coords(&self, event: &GdkEvent) -> Option<crate::gdk_event::GdkEventPoint> {
        self.widget()
            .current_event_runtime()
            .ok()
            .flatten()
            .and_then(|rt| rt.event_coordinates().point(event, &self.widget()).ok())
            .or_else(|| event.get_coords())
    }

    fn point(&self, event: &GdkEvent) -> Option<MenuItem> {
        let a = self.widget().allocation();
        let point = self.coords(event)?;
        let (x, y) = (point.x.floor() as i32, point.y.floor() as i32);
        if y < 0 || y >= a.height || x < 0 || x >= a.width {
            return None;
        }
        self.items().into_iter().find(|i| {
            let r = i.widget().allocation();
            i.is_selectable() && x >= r.x - a.x && x < r.x - a.x + r.width
        })
    }

    fn drag_position(&self, origin: usize, dx: f64, count: usize) -> f32 {
        let a = self.widget().allocation();
        let cell = ((a.width - 2 * PAD).max(1) as f64) / (count.max(1) as f64);
        let delta = if self.rtl() { -dx } else { dx } / cell;
        (origin as f64 + delta).clamp(0.0, (count.saturating_sub(1)) as f64) as f32
    }

    pub(super) fn input(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        use crate::gdk_event::GdkEventType as E;
        let s = self.state();
        let shell = self.shell();
        let kind = event.get_event_type();
        if matches!(kind, E::GrabBroken | E::FocusChange) {
            let was_dragging = s.dragging.replace(false);
            let had_pressed = s.pressed.take().is_some();
            if was_dragging {
                self.retarget(false)?;
            } else if had_pressed {
                self.widget().queue_draw()?;
            }
        }
        if shell.is_active() {
            return Ok(false);
        }
        match kind {
            E::Scroll => return self.scroll(event),
            E::EnterNotify | E::MotionNotify => {
                if let Some((_, start_x, start_y, origin)) = s.pressed.get() {
                    if s.persistent
                        && let Some(pt) = self.coords(event)
                    {
                        let (dx, dy) = (pt.x - start_x, pt.y - start_y);
                        if !s.dragging.get() && dx.abs() > DRAG_THRESHOLD && dx.abs() > dy.abs() {
                            s.dragging.set(true);
                            s.hover.set(None);
                            if let Some(id) = s.tick.take() {
                                self.widget().remove_tick_callback(id);
                            }
                        }
                        if s.dragging.get() {
                            let items = self.items();
                            if !items.is_empty() {
                                let pos = self.drag_position(origin, dx, items.len());
                                let mut motion = s.motion.get();
                                let prev_pos = motion.position();
                                if (prev_pos - pos).abs() > 1e-4 {
                                    motion.set_drag_position(
                                        pos,
                                        SelectorRect::from_horizontal_slot(pos.round() as usize, 1., 1.),
                                    );
                                    s.motion.set(motion);
                                    self.queue_pill_span_draw(prev_pos, pos)?;
                                }
                            }
                        }
                    } else if !s.persistent {
                        self.highlight(self.point(event).map(|i| i.id()))?;
                    }
                } else if s.pending.get().is_none()
                    && crate::effects::current_effect_settings()
                        .effective_hover()
                        .effective_strength()
                        > 0.
                {
                    self.highlight(self.point(event).map(|i| i.id()))?;
                }
            }
            E::LeaveNotify => {
                if !s.dragging.get() {
                    self.highlight(None)?;
                }
            }
            E::ButtonPress if event.get_button() == Some(1) => {
                let Some(item) = self.point(event) else {
                    return Ok(false);
                };
                let pt = self.coords(event).unwrap_or_default();
                let had_pending = s.pending.take().is_some();
                s.wheel.set(Wheel::default());
                s.dragging.set(false);
                self.widget().grab_focus()?;
                if has_menu(&item) {
                    return Ok(false);
                }
                let origin = self
                    .items()
                    .iter()
                    .position(|i| i.id() == item.id())
                    .unwrap_or(0);
                s.pressed.set(Some((item.id(), pt.x, pt.y, origin)));
                if had_pending {
                    self.retarget(false)?;
                }
                if !s.persistent {
                    self.highlight(Some(item.id()))?;
                }
            }
            E::ButtonRelease if event.get_button() == Some(1) => {
                let Some((pressed, start_x, _, origin)) = s.pressed.take() else {
                    return Ok(false);
                };
                let was_dragging = s.dragging.replace(false);
                if s.persistent && was_dragging {
                    let items = self.items();
                    let pos = self
                        .coords(event)
                        .map(|pt| self.drag_position(origin, pt.x - start_x, items.len()))
                        .unwrap_or_else(|| s.motion.get().position());
                    let idx = (pos.round() as usize).min(items.len().saturating_sub(1));
                    if let Some(item) = items.get(idx)
                        && item.is_selectable()
                        && item.get_submenu().is_none()
                    {
                        s.hover.set(None);
                        if Some(item.id()) == s.selected.get() {
                            self.retarget(false)?;
                        } else {
                            shell.activate_item(item, true)?;
                        }
                    } else {
                        self.retarget(false)?;
                    }
                } else {
                    let target = self.point(event);
                    if let Some(ref item) = target
                        && pressed == item.id()
                        && !has_menu(item)
                    {
                        s.hover.set(None);
                        shell.activate_item(item, true)?;
                    } else {
                        s.hover.set(target.map(|i| i.id()));
                        if !s.persistent {
                            self.retarget(false)?;
                        } else {
                            self.widget().queue_draw()?;
                        }
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn key(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(key) = event.get_keyval() else {
            return Ok(false);
        };
        if event.get_state().unwrap_or(0)
            & (crate::accelerator::ACCEL_ALT | crate::accelerator::ACCEL_CONTROL)
            != 0
        {
            return Ok(false);
        }
        self.state().wheel.set(Wheel::default());
        self.commit_pending()?;
        let is = |name| key == crate::keysym::keyval_from_name(name);
        let items: Vec<_> = self
            .items()
            .into_iter()
            .filter(MenuItem::is_selectable)
            .collect();
        if items.is_empty() {
            return Ok(false);
        }
        let current = items
            .iter()
            .position(|i| Some(i.id()) == self.target())
            .unwrap_or(0);
        let next = if is("Home") {
            0
        } else if is("End") {
            items.len() - 1
        } else if is("Left") || is("Right") {
            if is("Right") != self.rtl() {
                (current + 1).min(items.len() - 1)
            } else {
                current.saturating_sub(1)
            }
        } else if is("Return") || is("KP_Enter") || is("space") || is("Down") {
            let item = &items[current];
            if is("Down") && !has_menu(item) {
                return Ok(false);
            }
            item.activate_item()?;
            return Ok(true);
        } else if is("Escape") {
            let s = self.state();
            let was_dragging = s.dragging.replace(false);
            s.pressed.set(None);
            let had_pending = s.pending.take().is_some();
            if was_dragging || had_pending {
                s.hover.set(None);
                self.retarget(false)?;
            } else {
                self.highlight(None)?;
            }
            return Ok(true);
        } else {
            return Ok(false);
        };
        let item = &items[next];
        if has_menu(item) {
            self.shell().select_item(item)?;
        } else if self.state().persistent {
            self.select(item)?
        } else {
            self.highlight(Some(item.id()))?
        }
        Ok(true)
    }

    pub(super) fn measure(&self, axis: WidgetLayoutAxis) -> Result<MenuAxisSize, ToolkitError> {
        let items = self.items();
        if items.is_empty() {
            return Ok(MenuAxisSize {
                minimum: 0,
                natural: 0,
            });
        }
        let horizontal = axis == WidgetLayoutAxis::Horizontal;
        let mut span = if horizontal { 0 } else { 35 };
        for item in &items {
            if let Some(label) = item.caption_label() {
                let req = label.widget().preferred_axis(axis, -1)?;
                span = span.max(
                    req.natural
                        + if horizontal {
                            24 + if has_menu(item) { ARROW } else { 0 }
                        } else {
                            10
                        },
                );
            }
        }
        let count = if horizontal { items.len() as i32 } else { 1 };
        let natural = span * count + 2 * PAD;
        Ok(MenuAxisSize {
            minimum: if horizontal {
                (48 * count + 2 * PAD).min(natural)
            } else {
                natural
            },
            natural,
        })
    }

    pub(super) fn allocate(&self, rect: MenuRect, baseline: i32) -> Result<(), ToolkitError> {
        self.widget().set_allocation_unchecked(rect)?;
        let items = self.items();
        let count = items.len() as i32;
        let w = (rect.width - 2 * PAD).max(0);
        for (i, item) in items.iter().enumerate() {
            let j = if self.rtl() {
                count - 1 - i as i32
            } else {
                i as i32
            };
            let left = w * j / count;
            let width = (w * (j + 1) / count - left).max(1);
            let r = menu_rect(
                rect.x + PAD + left,
                rect.y + PAD,
                width,
                (rect.height - 2 * PAD).max(1),
            );
            item.widget().size_allocate_with_baseline(r, baseline)?;
            if let Some(label) = item.caption_label() {
                let arrow = if has_menu(item) { ARROW } else { 0 };
                let text = label
                    .widget()
                    .preferred_axis(WidgetLayoutAxis::Horizontal, -1)?
                    .natural
                    .min((width - arrow - 6).max(1));
                let x = r.x + (width - text - arrow) / 2 + if self.rtl() { arrow } else { 0 };
                label
                    .widget()
                    .size_allocate(menu_rect(x, r.y, text, r.height))?;
            }
        }
        Ok(())
    }

    pub(super) fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let a = self.widget().allocation();
        let items = self.items();
        if items.is_empty() || a.width <= 2 * PAD || a.height <= 2 * PAD {
            return Ok(false);
        }
        let ctx = &draw.context;
        let theme = crate::theme::current_theme();
        let fx = crate::effects::current_effect_settings();
        let palette = &theme.palette;
        let style = crate::radio_button::RadioStyle::resolve(&theme, &fx);
        let track = PixelRect::new(a.x.into(), a.y.into(), a.width as u32, a.height as u32)?;
        let radius = if fx.effective_corners().enabled {
            a.height as f64 / 2.
        } else {
            0.
        };
        let (track_border_w, track_border_c) = if fx.effective_border_highlights().needs_rim_pass() {
            (
                1,
                if theme.variant.is_dark() {
                    RgbaPixel::new(255, 255, 255, 36)
                } else {
                    RgbaPixel::new(255, 255, 255, 196)
                },
            )
        } else {
            (0, RgbaPixel::TRANSPARENT)
        };
        ctx.fill_rounded_box(
            track,
            radius,
            theme.button_face().pixel(),
            track_border_w,
            track_border_c,
        )?;
        let hover_strength = fx.effective_hover().effective_strength();
        if self.state().persistent
            && !self.state().dragging.get()
            && hover_strength > 0.0
            && let Some(hover_id) = self.state().hover.get()
            && Some(hover_id) != self.target()
            && let Some(item) = items.iter().find(|i| i.id() == hover_id)
        {
            let hr = item.widget().allocation();
            if hr.width > 0 && hr.height > 0 {
                let rect = PixelRect::new(hr.x.into(), hr.y.into(), hr.width as u32, hr.height as u32)?;
                let rad = (radius - PAD as f64).max(0.);
                let tint = if fx.effective_hover().use_accent_tint {
                    theme.resolved_accent.base
                } else {
                    palette.text.primary
                };
                let alpha = (if theme.variant.is_dark() { 34.0 } else { 24.0 } * hover_strength)
                    .round()
                    .clamp(1.0, 255.0) as u8;
                ctx.fill_rounded_box(
                    rect,
                    rad,
                    tint.with_alpha(alpha).pixel(),
                    0,
                    RgbaPixel::TRANSPARENT,
                )?;
            }
        }
        let mut indicator = None;
        if self.target().is_some() {
            let pos = self
                .state()
                .motion
                .get()
                .position()
                .clamp(0., (items.len() - 1) as f32);
            let r = items[pos.round() as usize].widget().allocation();
            let slot = if self.rtl() {
                (items.len() - 1) as f32 - pos
            } else {
                pos
            };
            let x =
                a.x + PAD + (slot * (a.width - 2 * PAD) as f32 / items.len() as f32).round() as i32;
            let rect = PixelRect::new(x.into(), r.y.into(), r.width as u32, r.height as u32)?;
            let rad = (radius - PAD as f64).max(0.);
            let top = style.selected_fill_top;
            let bot = style.selected_fill_bottom;
            let mid = crate::frame::blend_rgba(top, bot, 0.55);
            if style.shadows_enabled {
                let shadow = PixelRect::new(rect.x(), rect.y() + 1, rect.width(), rect.height())?;
                ctx.fill_rounded_box(
                    shadow,
                    rad,
                    RgbaPixel::new(22, 36, 65, 45),
                    0,
                    RgbaPixel::TRANSPARENT,
                )?;
            }
            let gradient = style.gradients_enabled
                && ctx.fill_rounded_vertical_gradient(
                    rect,
                    [rad; 4],
                    top,
                    mid,
                    bot,
                    rect.y() as f64,
                    rect.bottom() as f64,
                    0.45,
                )?;
            if !gradient {
                ctx.fill_rounded_box(rect, rad, mid, 0, RgbaPixel::TRANSPARENT)?;
            }
            if style.highlights_enabled && rect.height() > 5 && rect.width() > 5 {
                let inner = PixelRect::new(
                    rect.x() + 1,
                    rect.y() + 1,
                    rect.width() - 2,
                    rect.height() - 2,
                )?;
                let mut rim = ctx.clone();
                if let Some(clip) =
                    ctx.clip
                        .intersection(PixelRect::new(inner.x(), inner.y(), inner.width(), 2)?)
                {
                    rim.clip = clip;
                    rim.fill_rounded_box(
                        inner,
                        (rad - 1.).max(0.),
                        RgbaPixel::TRANSPARENT,
                        1,
                        style.selected_top_highlight,
                    )?;
                }
            }
            indicator = Some(rect);
        }
        let mut arrows = Vec::new();
        for item in items {
            let Some(label) = item.caption_label() else {
                continue;
            };
            let r = item.widget().allocation();
            let cell = PixelRect::new(r.x.into(), r.y.into(), r.width as u32, r.height as u32)?;
            let Some(clip) = ctx.clip.intersection(cell) else {
                continue;
            };
            let c = label.widget().allocation();
            let menu = has_menu(&item);
            let base = if item.is_selectable() {
                palette.text.primary
            } else {
                palette.text.disabled
            }
            .pixel();
            // Clip the foreground at both sliding edges. No label style changes or relayout on ticks.
            let mut paint = |left: i64, right: i64, color: RgbaPixel| -> Result<(), ToolkitError> {
                if right <= left {
                    return Ok(());
                }
                let mut part = ctx.clone();
                part.clip = PixelRect::new(left, clip.y(), (right - left) as u32, clip.height())?;
                label.draw_caption(&part, ProfiledColor::from_pixel(color, RgbProfile::Srgb))?;
                if menu {
                    let x = if self.rtl() {
                        c.x - 12
                    } else {
                        c.x + c.width + 12
                    };
                    crate::combo_box::push_chevron(
                        &mut arrows,
                        x as f64,
                        (r.y as f64 + r.height as f64 / 2.).round(),
                        item.submenu_is_mapped(),
                        color,
                        Some(crate::vector_render::VectorClipRect::from_rect(part.clip)?),
                    )?;
                }
                Ok(())
            };
            if let Some(p) = indicator.and_then(|p| clip.intersection(p)) {
                paint(clip.x(), p.x(), base)?;
                paint(p.x(), p.right(), style.dot_color)?;
                paint(p.right(), clip.right(), base)?;
            } else {
                paint(clip.x(), clip.right(), base)?
            }
        }
        if !arrows.is_empty() {
            ctx.paint_vector_paints(&arrows)?;
        }
        if self.widget().has_visible_focus()? {
            ctx.fill_rounded_box(track, radius, RgbaPixel::TRANSPARENT, 2, style.focus_ring)?;
        }
        Ok(false)
    }
}

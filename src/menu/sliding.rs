//! SlidingController uses real MenuItems for event routing, focus and popup ownership.
//! Only the strip layout and the shared moving indicator differ from MenuBar.
use super::*;
use crate::color::{ProfiledColor, RgbProfile};
use crate::motion::{SlidingSelectorController, current_motion_settings};
use crate::surface::RgbaPixel;
use crate::widget::{WidgetDraw, WidgetTickId};

const PAD: i32 = 3;
const ARROW: i32 = 19;

/// A horizontal selector or command strip. Stack instances in a vertical WidgetBox.
/// Only segments with a populated submenu have a disclosure chevron.
#[derive(Clone)]
pub struct SlidingController(MenuBar);

pub(super) struct State {
    persistent: bool,
    selected: Cell<Option<MenuItemId>>,
    hover: Cell<Option<MenuItemId>>,
    pressed: Cell<Option<MenuItemId>>,
    wheel: Cell<f64>,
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
            let _ = slider.widget().queue_resize();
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
            selected: Cell::new(None),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            wheel: Cell::new(0.),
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
        if !self.state().persistent || item.get_submenu().is_some() || !item.is_selectable() {
            return Err(prop_err());
        }
        self.commit(Some(item))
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
        if !enabled(s.pending.get()) {
            s.pending.set(None)
        }
        if !enabled(s.hover.get()) {
            s.hover.set(None)
        }
        if !enabled(s.pressed.get()) {
            s.pressed.set(None)
        }
        if s.persistent
            && !items.iter().any(|i| {
                Some(i.id()) == s.selected.get() && i.is_selectable() && i.get_submenu().is_none()
            })
        {
            let first = items
                .iter()
                .find(|i| i.is_selectable() && i.get_submenu().is_none());
            let _ = self.commit(first);
        }
        let _ = self.retarget(false);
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
        s.pending.set(None);
        let changed = s.selected.replace(id) != id;
        s.hover.set(None);
        self.retarget(false)?;
        if changed && let Some(item) = item {
            s.changed.emit(item);
        }
        Ok(())
    }

    pub(super) fn highlight(&self, id: Option<MenuItemId>) -> Result<(), ToolkitError> {
        if self.state().pending.get().is_some() {
            return Ok(());
        }
        if self.state().hover.replace(id) != id {
            self.retarget(false)?
        }
        Ok(())
    }

    fn target(&self) -> Option<MenuItemId> {
        self.state()
            .pending
            .get()
            .or(self.state().hover.get())
            .or(self.state().selected.get())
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
        if !widget.get_mapped() || !settings.effective_motion_enabled() {
            motion = SlidingSelectorController::new_1d(index, 1.);
        } else if index != motion.target_index() {
            if wheel {
                motion.retarget_wheel_1d(index, 1., &settings)
            } else {
                motion.set_duration_ms(settings.selector_slide_ms);
                motion.select_1d(index, 1., &settings)
            }
        }
        s.motion.set(motion);
        if motion.needs_frame() && s.tick.get().is_none() {
            let weak = Rc::downgrade(&self.0.0);
            let last = Cell::new(None);
            let id = widget.add_tick_callback(move |ev| {
                let Some(slider) = weak.upgrade().and_then(Self::from_inner) else {
                    return false;
                };
                let now = ev.clock.get_frame_time().unwrap_or_default();
                let dt = last
                    .replace(Some(now))
                    .map_or(0., |prev| (now - prev) as f32 / 1000.);
                slider.advance(dt)
            })?;
            s.tick.set(Some(id));
        }
        Ok(widget.queue_draw()?)
    }

    fn advance(&self, dt: f32) -> bool {
        let s = self.state();
        let mut motion = s.motion.get();
        let running = self.widget().get_mapped() && motion.step(dt, &current_motion_settings());
        if !running {
            motion = SlidingSelectorController::new_1d(motion.target_index(), 1.);
            s.tick.set(None);
        }
        s.motion.set(motion);
        let _ = self.widget().queue_draw();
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

    fn scroll(&self, delta: f64) -> Result<bool, ToolkitError> {
        let s = self.state();
        if !s.persistent || !delta.is_finite() || delta == 0. {
            return Ok(false);
        }
        let prev = s.wheel.get();
        let total = if prev * delta < 0. {
            delta
        } else {
            prev + delta
        };
        s.wheel.set(total.fract());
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
            .saturating_add_signed(total as isize)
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

    fn point(&self, event: &GdkEvent) -> Option<MenuItem> {
        let a = self.widget().allocation();
        let point = self
            .widget()
            .current_event_runtime()
            .ok()
            .flatten()
            .and_then(|rt| rt.event_coordinates().point(event, &self.widget()).ok())
            .or_else(|| event.get_coords())?;
        let (x, y) = (point.x.floor() as i32, point.y.floor() as i32);
        if y < 0 || y >= a.height || x < 0 || x >= a.width {
            return None;
        }
        self.items().into_iter().find(|i| {
            let r = i.widget().allocation();
            i.is_selectable() && x >= r.x - a.x && x < r.x - a.x + r.width
        })
    }

    pub(super) fn input(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        use crate::gdk_event::{GdkEventType as E, GdkScrollDirection as D};
        let s = self.state();
        let shell = self.shell();
        let kind = event.get_event_type();
        if matches!(kind, E::GrabBroken | E::FocusChange) {
            s.pressed.set(None);
        }
        if shell.is_active() {
            return Ok(false);
        }
        match kind {
            E::Scroll if !event.get_pointer_emulated() => {
                let delta = match event.get_scroll_direction() {
                    Some(D::Up | D::Left) => -1.,
                    Some(D::Down | D::Right) => 1.,
                    _ => event
                        .get_scroll_deltas()
                        .map_or(0., |d| if d.x.abs() > d.y.abs() { d.x } else { d.y }),
                };
                return self.scroll(delta);
            }
            E::EnterNotify | E::MotionNotify => {
                if s.pending.get().is_none()
                    && (s.pressed.get().is_some()
                        || crate::effects::current_effect_settings()
                            .effective_hover()
                            .effective_strength()
                            > 0.)
                {
                    self.highlight(self.point(event).map(|i| i.id()))?;
                }
            }
            E::LeaveNotify => self.highlight(None)?,
            E::ButtonPress if event.get_button() == Some(1) => {
                let Some(item) = self.point(event) else {
                    return Ok(false);
                };
                s.pending.set(None);
                self.widget().grab_focus()?;
                self.highlight(Some(item.id()))?;
                if has_menu(&item) {
                    return Ok(false);
                }
                s.pressed.set(Some(item.id()));
            }
            E::ButtonRelease if event.get_button() == Some(1) => {
                let Some(pressed) = s.pressed.take() else {
                    return Ok(false);
                };
                self.highlight(None)?;
                if let Some(item) = self.point(event)
                    && (pressed == item.id() || s.persistent)
                    && !has_menu(&item)
                {
                    shell.activate_item(&item, true)?;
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
            self.highlight(None)?;
            return Ok(true);
        } else {
            return Ok(false);
        };
        let item = &items[next];
        if self.state().persistent && !has_menu(item) {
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
        use crate::chrome::{ChromeInteractionState, PillVariant, resolve_pill_chrome};
        let a = self.widget().allocation();
        let items = self.items();
        if items.is_empty() || a.width <= 2 * PAD || a.height <= 2 * PAD {
            return Ok(false);
        }
        let ctx = &draw.context;
        let theme = crate::theme::current_theme();
        let fx = crate::effects::current_effect_settings();
        let palette = &theme.palette;
        let spec = resolve_pill_chrome(
            &theme,
            &fx,
            PillVariant::ActiveIndicator,
            ChromeInteractionState::Selected,
            1000,
        );
        let style = crate::radio_button::RadioStyle::resolve(&theme, &fx);
        let track = PixelRect::new(a.x.into(), a.y.into(), a.width as u32, a.height as u32)?;
        let radius = if spec.pill_radius_px > 0 {
            a.height as f64 / 2.
        } else {
            0.
        };
        ctx.fill_rounded_box(
            track,
            radius,
            theme.button_face().pixel(),
            spec.border_width_px,
            palette.borders.default.pixel(),
        )?;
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
            ctx.fill_rounded_box(
                rect,
                rad,
                if gradient {
                    RgbaPixel::TRANSPARENT
                } else {
                    mid
                },
                spec.border_width_px,
                style.selected_border,
            )?;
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
        ctx.paint_vector_paints(&arrows)?;
        if self.widget().has_visible_focus()? {
            ctx.fill_rounded_box(track, radius, RgbaPixel::TRANSPARENT, 2, style.focus_ring)?;
        }
        Ok(false)
    }
}

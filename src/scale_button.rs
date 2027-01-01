//! Module: hex_toolkit.scale_button
//! Purpose: Own value buttons, popup sliders and explicit icon resolution.

use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER};
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::context::{RuntimeTimer, WeakRuntimeTimingService};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass};
use crate::gdk_event::{GDK_BUTTON_MIDDLE, GdkEvent, GdkEventMask, GdkScrollDirection};
use crate::icon_set::{IconSize, IconSizes};
use crate::image::{ButtonSymbol, Image};
use crate::popover::{Popover, PopoverPosition};
use crate::scale::{Scale, ScaleChangeKind};
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, Label, WidgetChange, WidgetError, WidgetEventKind, WidgetState, WidgetStateFlags};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_object::{OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetObject};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

const PAGE_STEP_MULTIPLIER: f64 = 10.0;
const CLICK_TIMEOUT_MS: u64 = 250;
const SCALE_SIZE: i32 = 148;
const DEFAULT_ICON: &str = "scale-symbolic";
const POPUP_KEYS: [u32; 5] = [0x20, 0xff80, 0xff0d, 0xfe34, 0xff8d];
const POPDOWN_KEY: u32 = 0xff1b;
const SCALE_BUTTON_PROPERTIES: [&str; 6] = ["adjustment", "value", "icons", "size", "orientation", "use-symbolic"];
const BOX_SPACING: i16 = 8;
const VOLUME_ICONS: [&str; 4] = ["audio-volume-muted", "audio-volume-high", "audio-volume-low", "audio-volume-medium"];
const VOLUME_SYMBOLIC_ICONS: [&str; 4] = ["audio-volume-muted-symbolic", "audio-volume-high-symbolic", "audio-volume-low-symbolic", "audio-volume-medium-symbolic"];

fn source(e: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("scale button: source: {:?}", format!("{e:?}")))
}
fn invalid_size() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "scale button: invalid size") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScaleButtonIconRequest<'a> { pub name: &'a str, pub size: IconSize, pub width: i32, pub height: i32 }

pub trait ScaleButtonIcons {
    fn resolve(&self, name: &str, pixel_size: i32) -> Result<Option<Image>, ToolkitError>;
    fn resolve_request(&self, req: &ScaleButtonIconRequest<'_>) -> Result<Option<Image>, ToolkitError> {
        self.resolve(req.name, req.width.max(req.height))
    }
}

struct State { icons: Vec<String>, size: IconSize, selected_icon: Option<String> }

struct Inner {
    button: Button, scale: Scale, plus: Button, minus: Button, popup: Popover, image: Image,
    body: WidgetBox, plus_child: WidgetBoxChildId, minus_child: WidgetBoxChildId,
    events: RefCell<Vec<(WidgetState, HandlerId)>>,
    timing: RefCell<Option<WeakRuntimeTimingService>>,
    timing_controller: RefCell<Option<EventController>>,
    repeat: RefCell<Option<RuntimeTimer>>,
    direction: Cell<f64>,
    state: RefCell<State>,
    handlers: RefCell<Vec<(Button, HandlerId)>>,
    icons: Option<Rc<dyn ScaleButtonIcons>>,
    icon_sizes: IconSizes,
    changed: Signal<f64>,
    popup_signal: Signal<()>,
    popup_after: Signal<()>,
    popdown_signal: Signal<()>,
    popdown_after: Signal<()>,
    error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for (b, id) in self.handlers.get_mut().drain(..) { b.disconnect_clicked(id); }
        for (w, id) in self.events.get_mut().drain(..) { w.disconnect_event(id); }
        drop(self.repeat.get_mut().take());
        self.popup.widget().destroy();
        self.button.widget().destroy();
    }
}

/// A compact button that opens a native scale with decrease and increase buttons.
/// The wheel changes the value by one step. The end buttons use the page increment.
#[derive(Clone)]
pub struct ScaleButton(Rc<Inner>);

impl WidgetObject for ScaleButton {
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        WidgetActivationConnection::for_button(&self.button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.button.show_all_children() }
}

struct ScaleButtonTiming(Weak<Inner>);
impl EventControllerClass for ScaleButtonTiming {
    fn set_runtime_timing(&self, _: &EventController, svc: WeakRuntimeTimingService) -> Result<(), ControllerError> {
        if let Some(i) = self.0.upgrade() { i.timing.replace(Some(svc)); }
        Ok(())
    }
}

fn with_button(weak: &Weak<Inner>, f: impl FnOnce(&ScaleButton) -> Result<(), ToolkitError>) {
    if let Some(i) = weak.upgrade() {
        let b = ScaleButton(i);
        if let Err(e) = f(&b) { b.0.error.replace(Some(e)); }
    }
}

impl ScaleButton {
    /// Create a vertical scale button with a theme-colored sliders icon.
    pub fn with_range(min: f64, max: f64, step: f64) -> Result<Self, ToolkitError> {
        Self::new(IconSize::BUTTON.0, min, max, step, &[], None)
    }

    pub fn new(size: i32, min: f64, max: f64, step: f64, icons: &[String], provider: Option<Rc<dyn ScaleButtonIcons>>) -> Result<Self, ToolkitError> {
        if min >= max || step <= 0. {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "scale button: invalid range or step"));
        }
        let adj = Adjustment::new(min, min, max, step, step * PAGE_STEP_MULTIPLIER, 0.0).map_err(source)?;
        let size = scale_button_icon_size(size)?;
        let button = Button::new_empty();
        button.widget().set_constructed_type("GtkScaleButton", "button");
        let scale = Scale::new(BoxOrientation::Vertical, Some(adj)).map_err(source)?;
        scale.set_draw_value(false).map_err(source)?;
        scale.set_inverted(true);
        scale.widget().get_style_context()?.add_class("popup-scale")?;
        scale.widget().set_size_request(-1, SCALE_SIZE);
        button.set_focus_on_click(false)?;
        button.set_always_show_image(true)?;
        let trigger = button.widget();
        trigger.set_events(trigger.get_events().union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL))?;
        trigger.get_style_context()?.add_class("scale")?;
        trigger.get_accessible().map_err(source)?.set_name(Some("Adjust value"));
        let step_btn = |icon: &str, name: &str| -> Result<Button, ToolkitError> {
            let b = Button::new_empty();
            let img = Image::new_from_icon_name(Some(icon), IconSize::MENU, Rc::new(ButtonSymbol))?;
            img.widget().show()?;
            b.set_image(Some(&img))?;
            b.widget().get_style_context()?.add_class("scale-step")?;
            b.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
            b.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            b.widget().get_accessible().map_err(source)?.set_name(Some(name));
            Ok(b)
        };
        let plus = step_btn("list-add-symbolic", "Increase")?;
        let minus = step_btn("list-remove-symbolic", "Decrease")?;
        let body = WidgetBox::new(BoxOrientation::Vertical, BOX_SPACING);
        for c in [&plus.widget(), &scale.widget(), &minus.widget()] { c.set_visible(true)?; }
        let plus_child = body.pack_start(OwnedWidget::new(plus.clone()), false, true, 0).map_err(source)?;
        body.pack_start(OwnedWidget::new(scale.clone()), true, true, 0).map_err(source)?;
        let minus_child = body.pack_start(OwnedWidget::new(minus.clone()), false, true, 0).map_err(source)?;
        body.set_border_width(3);
        body.widget().set_visible(true)?;
        let popup = Popover::new(Some(&button.widget()))?;
        popup.widget().get_style_context()?.add_class("scale-popup")?;
        popup.set_child(Some(&OwnedWidget::new(body.clone()))).map_err(source)?;
        let res = Self(Rc::new(Inner {
            button, scale, plus, minus, popup, image: Image::new(), body, plus_child, minus_child,
            events: RefCell::new(Vec::new()), timing: RefCell::new(None), timing_controller: RefCell::new(None),
            repeat: RefCell::new(None), direction: Cell::new(0.0),
            state: RefCell::new(State { icons: icons.to_vec(), size, selected_icon: None }),
            handlers: RefCell::new(Vec::new()), icons: provider, icon_sizes: IconSizes::new(),
            changed: Signal::new(), popup_signal: Signal::new(), popup_after: Signal::new(),
            popdown_signal: Signal::new(), popdown_after: Signal::new(), error: RefCell::new(None),
        }));
        let w = Rc::downgrade(&res.0);
        res.0.scale.connect_value_changed(move |v| with_button(&w, |b| b.emit_value(*v)));
        let w = Rc::downgrade(&res.0);
        res.0.scale.connect_changed(move |k| {
            if *k == ScaleChangeKind::RangeChanged { with_button(&w, |b| { b.refresh_icon()?; b.sync_sensitivity() }); }
        });
        let w = Rc::downgrade(&res.0);
        res.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(i)) = (c, w.upgrade()) {
                for sig in [&i.popup_signal, &i.popup_after, &i.popdown_signal, &i.popdown_after] { sig.disconnect_all(); }
                i.changed.disconnect_all();
                i.popup.widget().destroy(); i.scale.widget().destroy();
                i.plus.widget().destroy(); i.minus.widget().destroy();
            }
        })?;
        for (child, dir) in [(res.0.plus.clone(), 1.0), (res.0.minus.clone(), -1.0)] {
            let w = Rc::downgrade(&res.0);
            let h = child.connect_clicked(move |_| with_button(&w, |b| {
                let a = b.get_adjustment();
                b.set_value(a.get_value() + dir * a.get_page_increment())
            }))?;
            res.0.handlers.borrow_mut().push((child, h));
        }
        res.install_input()?;
        let w = Rc::downgrade(&res.0);
        res.0.popup.connect_closed(move |_| {
            with_button(&w, |b| {
                drop(b.0.repeat.take());
                b.widget().unset_state_flags(WidgetStateFlags::CHECKED)?;
                Ok(())
            });
        });
        let w = Rc::downgrade(&res.0);
        let h = res.0.button.connect_clicked(move |_| with_button(&w, |b| {
            if b.0.popup.widget().is_visible() { b.popdown() } else { b.popup() }
        }))?;
        res.0.handlers.borrow_mut().push((res.0.button.clone(), h));
        res.refresh_icon()?;
        res.sync_sensitivity()?;
        Ok(res)
    }

    pub fn widget(&self) -> WidgetState { self.0.button.widget().clone() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn get_adjustment(&self) -> Adjustment { self.0.scale.range().adjustment() }
    pub fn get_value(&self) -> f64 { self.get_adjustment().get_value() }
    pub fn get_minus_button(&self) -> Button { self.0.minus.clone() }
    pub fn get_plus_button(&self) -> Button { self.0.plus.clone() }
    pub fn get_scale(&self) -> Scale { self.0.scale.clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.take().or_else(|| self.0.popup.take_error()) }
    pub fn get_popup(&self) -> Popover { self.0.popup.clone() }
    pub fn get_popup_position(&self) -> PopoverPosition { self.0.popup.get_position() }

    /// Set the preferred side of the button, independently of the scale axis.
    /// The popover may flip to stay within the window.
    pub fn set_popup_position(&self, side: PopoverPosition) -> Result<(), ToolkitError> {
        self.0.popup.set_position(side)
    }

    pub fn get_orientation(&self) -> BoxOrientation { self.0.body.orientation() }
    pub fn selected_icon(&self) -> Option<String> { self.0.state.borrow().selected_icon.clone() }
    pub fn get_icon_size(&self) -> IconSize { self.0.state.borrow().size }
    fn notify(&self, prop: &'static str) { self.widget().notify_property(prop); }

    pub fn set_value(&self, v: f64) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.scale.set_value(v).map_err(source)
    }
    pub fn set_adjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        let adj = match adj { Some(a) => a, None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(source)? };
        self.widget().ensure_live()?;
        if self.get_adjustment().same_owner(&adj) { return Ok(()); }
        self.0.scale.set_adjustment(adj);
        self.notify("adjustment");
        Ok(())
    }
    pub fn set_icons(&self, icons: &[String]) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.state.borrow().icons == icons { return Ok(()); }
        self.0.state.borrow_mut().icons = icons.to_vec();
        self.refresh_icon()?;
        self.notify("icons");
        Ok(())
    }
    pub fn set_icon_size(&self, size: i32) -> Result<(), ToolkitError> {
        let size = scale_button_icon_size(size)?;
        self.widget().ensure_live()?;
        if self.0.state.borrow().size == size { return Ok(()); }
        {
            let mut state = self.0.state.borrow_mut();
            state.size = size;
            state.selected_icon = None;
        }
        self.refresh_icon()?;
        self.notify("size");
        Ok(())
    }
    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_orientation() == o { return Ok(()); }
        self.0.body.set_orientation(o).map_err(source)?;
        let vert = o == BoxOrientation::Vertical;
        self.0.body.reorder_child(self.0.plus_child, if vert { 0 } else { 2 })?;
        self.0.body.reorder_child(self.0.minus_child, if vert { 2 } else { 0 })?;
        self.0.scale.set_orientation(o);
        let (w, h) = if vert { (-1, SCALE_SIZE) } else { (SCALE_SIZE, -1) };
        self.0.scale.widget().set_size_request(w, h);
        self.0.scale.set_inverted(vert);
        self.notify("orientation");
        Ok(())
    }

    fn refresh_icon(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let n = self.get_adjustment().snapshot();
        let (name, size) = {
            let state = self.0.state.borrow();
            let icon = select_icon(&state.icons, n.lower, n.clamped_value(n.upper), n.value);
            if state.selected_icon.as_deref() == Some(icon) { return Ok(()); }
            (icon.to_owned(), state.size)
        };
        let supplied = if let Some(provider) = &self.0.icons {
            let (width, height) = if size == IconSize::INVALID { (0, 0) } else { self.0.icon_sizes.lookup(size).ok_or_else(invalid_size)? };
            provider.resolve_request(&ScaleButtonIconRequest { name: &name, size, width, height })?
        } else { None };
        let image = if let Some(image) = supplied {
            image
        } else {
            let icon = match name.as_str() {
                n if VOLUME_SYMBOLIC_ICONS.contains(&n) => n,
                "" | "image-missing" => DEFAULT_ICON,
                n if self.0.icons.is_none() => n,
                n => VOLUME_ICONS.iter().position(|v| *v == n).map_or(DEFAULT_ICON, |i| VOLUME_SYMBOLIC_ICONS[i]),
            };
            let builtin = icon == DEFAULT_ICON || VOLUME_SYMBOLIC_ICONS.contains(&icon);
            let image = &self.0.image;
            if builtin != image.icon_provider().is_some() {
                image.set_icon_provider(builtin.then(|| Rc::new(ButtonSymbol) as Rc<dyn crate::image::ImageIconProvider>))?;
            }
            image.set_from_icon_name(Some(icon), if size == IconSize::INVALID { IconSize::BUTTON } else { size })?;
            image.clone()
        };
        image.widget().show()?;
        if !self.0.button.image().is_some_and(|i| i.widget().shares_state_with(&image.widget())) {
            self.0.button.set_image(Some(&image))?;
        }
        self.0.state.borrow_mut().selected_icon = Some(name);
        Ok(())
    }

    fn sync_sensitivity(&self) -> Result<(), ToolkitError> {
        let n = self.get_adjustment().snapshot();
        self.0.plus.widget().set_sensitive(n.value < n.clamped_value(n.upper))?;
        self.0.minus.widget().set_sensitive(n.lower < n.value)?;
        Ok(())
    }

    fn emit_value(&self, v: f64) -> Result<(), ToolkitError> {
        self.refresh_icon()?;
        self.sync_sensitivity()?;
        self.0.changed.emit(&v);
        self.notify("value");
        Ok(())
    }

    pub fn popup(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.popup_signal.emit(&());
        let r = self.popup_default();
        self.0.popup_after.emit(&());
        r
    }
    pub(crate) fn popup_default(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.0.popup.popup()?;
        self.widget().set_state_flags(WidgetStateFlags::CHECKED, false)?;
        self.0.scale.widget().grab_focus()?;
        Ok(())
    }
    pub fn popdown(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.popdown_signal.emit(&());
        let r = self.popdown_default();
        self.0.popdown_after.emit(&());
        r
    }
    pub(crate) fn popdown_default(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.popup.popdown()
    }

    fn install_input(&self) -> Result<(), ToolkitError> {
        let mut events = Vec::new();
        for (c, dir) in [(self.0.plus.widget().clone(), 1.0), (self.0.minus.widget().clone(), -1.0)] {
            let w1 = Rc::downgrade(&self.0);
            let p = c.connect_specific_event(WidgetEventKind::ButtonPress, move |ev| {
                if ev.event.get_button() != Some(1) { return false; }
                with_button(&w1, |b| b.start_repeat(dir));
                true
            })?;
            let w2 = Rc::downgrade(&self.0);
            let r = c.connect_specific_event(WidgetEventKind::ButtonRelease, move |_| { if let Some(i) = w2.upgrade() { drop(i.repeat.take()); } true })?;
            events.push((c.clone(), p)); events.push((c, r));
        }
        let widget = self.widget();
        let w = Rc::downgrade(&self.0);
        let scroll = widget.connect_specific_event(WidgetEventKind::Scroll, move |ev| {
            let mut ok = false; with_button(&w, |b| { ok = b.scroll(&ev.event)?; Ok(()) }); ok
        })?;
        events.push((widget.clone(), scroll));
        for target in [&widget, &self.0.scale.widget(), &self.0.popup.widget()] {
            let w = Rc::downgrade(&self.0);
            let keys = target.connect_specific_event(WidgetEventKind::KeyPress, move |ev| {
                let mut handled = false;
                with_button(&w, |b| { handled = b.key_binding(&ev.event)?; Ok(()) });
                handled
            })?;
            events.push((target.clone(), keys));
        }
        self.0.events.borrow_mut().extend(events);
        let ctrl = EventController::with_class(&widget, Rc::new(ScaleButtonTiming(Rc::downgrade(&self.0)))).map_err(source)?;
        self.0.timing_controller.replace(Some(ctrl));
        Ok(())
    }

    fn start_repeat(&self, dir: f64) -> Result<(), ToolkitError> {
        drop(self.0.repeat.take());
        self.0.direction.set(dir * self.get_adjustment().get_page_increment());
        if self.repeat_step()? { self.schedule_repeat(); }
        Ok(())
    }
    fn schedule_repeat(&self) {
        let Some(svc) = self.0.timing.borrow().as_ref().and_then(|t| t.upgrade()) else { return; };
        let w = Rc::downgrade(&self.0);
        if let Ok(t) = svc.timeout(CLICK_TIMEOUT_MS, move || with_button(&w, |b| { if b.repeat_step()? { b.schedule_repeat(); } Ok(()) })) {
            drop(self.0.repeat.replace(Some(t)));
        }
    }
    fn repeat_step(&self) -> Result<bool, ToolkitError> {
        let n = self.get_adjustment().snapshot();
        let v = n.clamped_value(n.value + self.0.direction.get());
        self.set_value(v)?;
        Ok(v != n.value && v > n.lower && v < n.clamped_value(n.upper))
    }

    fn key_binding(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let mods = ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;
        let Some(key) = ev.get_keyval() else { return Ok(false); };
        let state = ev.get_state().unwrap_or(0) & mods;
        if state != 0 && !(key == 0x2b && state == ACCEL_SHIFT) { return Ok(false); }
        let open = self.0.popup.widget().is_visible();
        if POPUP_KEYS.contains(&key) {
            if open { self.popdown()?; } else { self.popup()?; }
        } else if key == POPDOWN_KEY && open {
            self.popdown()?;
        } else {
            let n = self.get_adjustment().snapshot();
            let value = match key {
                0xff52 | 0xff53 | 0xffab | 0x2b => n.value + n.step_increment,
                0xff51 | 0xff54 | 0xffad | 0x2d => n.value - n.step_increment,
                0xff55 => n.value + n.page_increment,
                0xff56 => n.value - n.page_increment,
                0xff50 => n.lower,
                0xff57 => n.upper,
                _ => return Ok(false),
            };
            self.set_value(value)?;
        }
        Ok(true)
    }

    fn scroll(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let n = self.get_adjustment().snapshot();
        let step = n.step_increment;
        let v = n.value;
        let next = match (ev.get_scroll_direction(), ev.get_scroll_deltas()) {
            (Some(GdkScrollDirection::Up | GdkScrollDirection::Right), _) => v + step,
            (Some(GdkScrollDirection::Down | GdkScrollDirection::Left), _) => v - step,
            (Some(_), _) => v,
            (None, Some(d)) => v + if d.y == 0. { d.x } else { -d.y } * step,
            (None, None) => return Ok(false),
        };
        self.set_value(next)?;
        Ok(true)
    }

    crate::signal_methods! {
        pub connect connect_value_changed(&f64) => [0.changed];
        pub connect connect_popup(&()) => [0.popup_signal];
        pub connect connect_popup_after(&()) => [0.popup_after];
        pub connect connect_popdown(&()) => [0.popdown_signal];
        pub connect connect_popdown_after(&()) => [0.popdown_after];
    }

    pub fn connect_property_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId {
        self.widget().connect_notify_details(&SCALE_BUTTON_PROPERTIES, move |e| cb(&e.name))
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.changed.disconnect(h) || self.widget().disconnect_notify(h)
            || self.0.popup_signal.disconnect(h) || self.0.popup_after.disconnect(h)
            || self.0.popdown_signal.disconnect(h) || self.0.popdown_after.disconnect(h)
    }
}

fn scale_button_icon_size(v: i32) -> Result<IconSize, ToolkitError> {
    if (IconSize::INVALID.0..=IconSize::DIALOG.0).contains(&v) { Ok(IconSize(v)) } else { Err(invalid_size()) }
}

fn select_icon(icons: &[String], lo: f64, hi: f64, v: f64) -> &str {
    if icons.first().is_none_or(String::is_empty) { return DEFAULT_ICON; }
    match icons.len() {
        1 => &icons[0],
        2 => if v < lo + (hi - lo) / 2.0 { &icons[0] } else { &icons[1] },
        n => {
            if v == lo { return &icons[0]; }
            if v == hi { return &icons[1]; }
            let i = ((v - lo) / ((hi - lo) / (n - 2) as f64)) as usize + 2;
            &icons[i.min(n - 1)]
        }
    }
}

/// A ScaleButton for an application volume in the range 0.0 to 1.0.
/// Vertical by default. Use `set_orientation` to switch to a horizontal slider.
/// Middle-click mutes or restores the previous level. The initial restore level is 50%.
#[derive(Clone)]
pub struct VolumeButton {
    button: ScaleButton,
    state: Rc<VolumeState>,
}

struct VolumeState {
    restore: Cell<f64>,
    percent: Cell<u8>,
    label: OnceCell<Label>,
}

impl VolumeState {
    fn toggle(&self, button: &ScaleButton) -> Result<(), ToolkitError> {
        let n = button.get_adjustment().snapshot();
        let span = n.clamped_value(n.upper) - n.lower;
        button.set_value(if n.value > n.lower { n.lower } else { n.lower + self.restore.get() * span })
    }
}

impl std::ops::Deref for VolumeButton {
    type Target = ScaleButton;
    fn deref(&self) -> &ScaleButton { &self.button }
}

impl VolumeButton {
    pub fn new(provider: Option<Rc<dyn ScaleButtonIcons>>) -> Result<Self, ToolkitError> {
        let button = ScaleButton::new(IconSize::LARGE_TOOLBAR.0, 0., 1., 0.02, &volume_icons(true), provider)?;
        let w = button.widget();
        w.set_constructed_type("GtkVolumeButton", "button");
        w.get_style_context()?.add_class("volume")?;
        w.get_accessible().map_err(source)?.set_name(Some("Volume"));
        w.set_has_tooltip(true)?;
        let state = Rc::new(VolumeState { restore: Cell::new(0.5), percent: Cell::new(0), label: OnceCell::new() });
        let weak = Rc::downgrade(&button.0);
        let info = state.clone();
        button.0.scale.connect_changed(move |kind| {
            if !matches!(kind, ScaleChangeKind::ValueChanged | ScaleChangeKind::RangeChanged) { return; }
            with_button(&weak, |b| {
                let level = volume_level(b);
                if level > 0. { info.restore.set(level); }
                let percent = if level == 0. { 0 } else if level >= 1. { 100 }
                    else { (level * 100.).round().clamp(1., 99.) as u8 };
                if info.percent.replace(percent) == percent { return Ok(()); }
                if let Some(label) = info.label.get() {
                    label.set_text(format!("{percent}%"))?;
                }
                if b.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT) {
                    let _ = b.widget().trigger_tooltip_query();
                }
                Ok(())
            });
        });
        let info = state.clone();
        w.connect_query_tooltip(move |q| {
            let text = match info.percent.get() {
                0 => "Muted".to_owned(),
                100 => "Full Volume".to_owned(),
                n => format!("{n}%"),
            };
            q.tooltip.set_text(Some(&text)).is_ok()
        })?;
        let weak = Rc::downgrade(&button.0);
        let info = state.clone();
        let press = w.connect_specific_event(WidgetEventKind::ButtonPress, move |ev| {
            if ev.event.get_button() != Some(GDK_BUTTON_MIDDLE) { return false; }
            with_button(&weak, |b| info.toggle(b));
            true
        })?;
        button.0.events.borrow_mut().push((w, press));
        Ok(Self { button, state })
    }

    pub fn widget(&self) -> WidgetState { self.button.widget() }
    pub fn scale_button(&self) -> ScaleButton { self.button.clone() }
    pub fn is_muted(&self) -> bool { self.state.percent.get() == 0 }
    pub fn toggle_mute(&self) -> Result<(), ToolkitError> { self.state.toggle(&self.button) }
    pub fn set_muted(&self, muted: bool) -> Result<(), ToolkitError> {
        if muted != self.is_muted() { self.toggle_mute()?; }
        Ok(())
    }

    /// Optional live readout. Pack it beside the button in the surrounding toolbar.
    pub fn percentage_label(&self) -> Label {
        self.state.label.get_or_init(|| {
            let label = Label::new(format!("{}%", self.state.percent.get()));
            label.set_width_chars(4);
            label.set_xalign(1.);
            label
        }).clone()
    }

    pub fn use_symbolic(&self) -> bool {
        self.button.0.state.borrow().icons.first().is_some_and(|n| n == VOLUME_SYMBOLIC_ICONS[0])
    }
    pub fn set_use_symbolic(&self, symbolic: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.use_symbolic() == symbolic { return Ok(()); }
        self.button.set_icons(&volume_icons(symbolic))?;
        self.button.notify("use-symbolic");
        Ok(())
    }
}

impl WidgetObject for VolumeButton {
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        WidgetActivationConnection::for_button(&self.scale_button().button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.button.show_all_children() }
}

fn volume_level(button: &ScaleButton) -> f64 {
    let n = button.get_adjustment().snapshot();
    let span = n.clamped_value(n.upper) - n.lower;
    if span > 0. { (n.value - n.lower) / span } else { 0. }
}

fn volume_icons(symbolic: bool) -> Vec<String> {
    let [muted, high, low, medium] = if symbolic { VOLUME_SYMBOLIC_ICONS } else { VOLUME_ICONS };
    // ScaleButton reserves the first two entries for the endpoints.
    [muted, high, low, medium, high].into_iter().map(str::to_owned).collect()
}

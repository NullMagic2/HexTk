//! Module: hex_toolkit.scale_button
//! Purpose: Own value buttons, popup sliders and explicit icon resolution.

use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER};
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::context::{RuntimeTimer, WeakRuntimeTimingService};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass};
use crate::gdk_event::{GdkEvent, GdkScrollDirection};
use crate::icon_set::{IconSize, IconSizes};
use crate::image::Image;
use crate::popover::Popover;
use crate::scale::{Scale, ScaleChangeKind};
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, ButtonRelief, WidgetChange, WidgetError, WidgetEventKind, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId, WidgetBoxPack, WidgetBoxPacking};
use crate::widget_object::{OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const PAGE_STEP_MULTIPLIER: f64 = 10.0;
const CLICK_TIMEOUT_MS: u64 = 250;
const SCALE_SIZE: i32 = 100;
const POPUP_KEYS: [u32; 5] = [0x20, 0xff80, 0xff0d, 0xfe34, 0xff8d];
const POPDOWN_KEY: u32 = 0xff1b;
const SCALE_BUTTON_PROPERTIES: [&str; 5] = ["adjustment", "value", "icons", "size", "use-symbolic"];
const BOX_SPACING: i16 = 4;
const VOLUME_EPSILON: f64 = 1e-10;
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

struct State { icons: Vec<String>, size: IconSize, orientation: BoxOrientation, selected_icon: Option<String> }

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
    pub fn new(size: i32, min: f64, max: f64, step: f64, icons: &[String], provider: Option<Rc<dyn ScaleButtonIcons>>) -> Result<Self, ToolkitError> {
        let adj = Adjustment::new(min, min, max, step, step * PAGE_STEP_MULTIPLIER, 0.0).map_err(source)?;
        Self::with_class(size, adj, icons, provider)
    }

    fn with_class(size: i32, adj: Adjustment, icons: &[String], provider: Option<Rc<dyn ScaleButtonIcons>>) -> Result<Self, ToolkitError> {
        let size = scale_button_icon_size(size)?;
        let button = Button::new("");
        button.widget().set_constructed_type("GtkScaleButton", "button");
        let scale = Scale::new(BoxOrientation::Vertical, Some(adj)).map_err(source)?;
        scale.set_draw_value(false).map_err(source)?;
        scale.set_inverted(true);
        scale.widget().set_size_request(-1, SCALE_SIZE);
        button.set_relief(ButtonRelief::None)?;
        button.set_focus_on_click(false)?;
        button.widget().get_style_context().map_err(source)?.add_class("scale").map_err(source)?;
        let step_btn = |icon: &str| -> Result<Button, ToolkitError> {
            let b = Button::new("");
            let img = Image::new();
            img.set_from_icon_name(Some(icon), IconSize::BUTTON).map_err(source)?;
            img.widget().set_visible(true)?;
            b.set_image(Some(&img))?;
            b.set_relief(ButtonRelief::None)?;
            Ok(b)
        };
        let (plus, minus) = (step_btn("list-add-symbolic")?, step_btn("list-remove-symbolic")?);
        let body = WidgetBox::new(BoxOrientation::Vertical, BOX_SPACING);
        for c in [&plus.widget(), &scale.widget(), &minus.widget()] { c.set_visible(true)?; }
        let plus_child = body.pack_start(OwnedWidget::new(plus.clone()), false, true, 0).map_err(source)?;
        body.pack_start(OwnedWidget::new(scale.clone()), true, true, 0).map_err(source)?;
        let minus_child = body.pack_end(OwnedWidget::new(minus.clone()), false, true, 0).map_err(source)?;
        body.widget().set_visible(true)?;
        let popup = Popover::new(Some(&button.widget())).map_err(source)?;
        popup.set_child(Some(&OwnedWidget::new(body.clone()))).map_err(source)?;
        let res = Self(Rc::new(Inner {
            button, scale, plus, minus, popup, image: Image::new(), body, plus_child, minus_child,
            events: RefCell::new(Vec::new()), timing: RefCell::new(None), timing_controller: RefCell::new(None),
            repeat: RefCell::new(None), direction: Cell::new(0.0),
            state: RefCell::new(State { icons: icons.to_vec(), size, orientation: BoxOrientation::Vertical, selected_icon: None }),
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
        res.install_step_repeat()?;
        let w = Rc::downgrade(&res.0);
        let h = res.0.button.connect_clicked(move |_| with_button(&w, ScaleButton::popup_default))?;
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
    pub fn get_popup(&self) -> Popover { self.0.popup.clone() }
    pub fn get_orientation(&self) -> BoxOrientation { self.0.state.borrow().orientation }
    pub fn selected_icon(&self) -> Option<String> { self.0.state.borrow().selected_icon.clone() }
    pub fn get_icon_size(&self) -> IconSize { self.0.state.borrow().size }
    fn notify(&self, prop: &'static str) { self.widget().notify_property(prop); }

    pub fn set_value(&self, v: f64) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.scale.set_value(v).map_err(source)?;
        self.notify("value");
        Ok(())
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
        self.0.state.borrow_mut().icons = icons.to_vec();
        self.refresh_icon()?;
        self.notify("icons");
        Ok(())
    }
    pub fn set_icon_size(&self, size: i32) -> Result<(), ToolkitError> {
        let size = scale_button_icon_size(size)?;
        self.widget().ensure_live()?;
        if self.0.state.borrow().size == size { return Ok(()); }
        self.0.state.borrow_mut().size = size;
        self.refresh_icon()?;
        self.notify("size");
        Ok(())
    }
    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_orientation() == o { return Ok(()); }
        self.0.state.borrow_mut().orientation = o;
        self.0.body.set_orientation(o).map_err(source)?;
        let vert = o == BoxOrientation::Vertical;
        let (p, m) = if vert { (WidgetBoxPack::Start, WidgetBoxPack::End) } else { (WidgetBoxPack::End, WidgetBoxPack::Start) };
        for (c, pack) in [(self.0.plus_child, p), (self.0.minus_child, m)] {
            self.0.body.set_child_packing(c, WidgetBoxPacking { expand: false, fill: true, padding: 0, pack }).map_err(source)?;
        }
        self.0.scale.set_orientation(o);
        let (w, h) = if vert { (-1, SCALE_SIZE) } else { (SCALE_SIZE, -1) };
        self.0.scale.widget().set_size_request(w, h);
        self.0.scale.set_inverted(vert);
        self.notify("orientation");
        Ok(())
    }

    fn refresh_icon(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let (icons, size) = { let s = self.0.state.borrow(); (s.icons.clone(), s.size) };
        let n = self.get_adjustment().snapshot();
        let name = select_icon(&icons, n.lower, n.upper, n.value).to_owned();
        let (w, h) = if size == IconSize::INVALID { (0, 0) } else { self.0.icon_sizes.lookup(size).ok_or_else(invalid_size)? };
        let req = ScaleButtonIconRequest { name: &name, size, width: w, height: h };
        let img = match &self.0.icons {
            Some(p) => p.resolve_request(&req)?,
            None => { self.0.image.set_from_icon_name(Some(&name), size).map_err(source)?; Some(self.0.image.clone()) }
        };
        if let Some(i) = &img { i.widget().set_visible(true)?; }
        let installed = match (self.0.button.image(), &img) {
            (Some(c), Some(i)) => c.widget().shares_state_with(&i.widget()),
            (None, None) => true,
            _ => false,
        };
        if !installed { self.0.button.set_image(img.as_ref())?; }
        self.0.button.set_always_show_image(true)?;
        self.0.state.borrow_mut().selected_icon = Some(name);
        Ok(())
    }

    fn sync_sensitivity(&self) -> Result<(), ToolkitError> {
        let n = self.get_adjustment().snapshot();
        self.0.plus.widget().set_sensitive(n.value < n.upper)?;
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
        self.0.popup.popup().map_err(source)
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
        drop(self.0.repeat.take());
        self.0.popup.popdown().map_err(source)
    }

    fn install_step_repeat(&self) -> Result<(), ToolkitError> {
        let mut events = Vec::new();
        for (c, dir) in [(self.0.plus.widget().clone(), 1.0), (self.0.minus.widget().clone(), -1.0)] {
            let w1 = Rc::downgrade(&self.0);
            let p = c.connect_specific_event(WidgetEventKind::ButtonPress, move |_| { with_button(&w1, |b| b.start_repeat(dir)); true })?;
            let w2 = Rc::downgrade(&self.0);
            let r = c.connect_specific_event(WidgetEventKind::ButtonRelease, move |_| { if let Some(i) = w2.upgrade() { drop(i.repeat.take()); } true })?;
            events.push((c.clone(), p)); events.push((c, r));
        }
        let widget = self.widget();
        let w = Rc::downgrade(&self.0);
        let scroll = widget.connect_specific_event(WidgetEventKind::Scroll, move |ev| {
            let mut ok = false; with_button(&w, |b| { ok = b.scroll(&ev.event)?; Ok(()) }); ok
        })?;
        let w = Rc::downgrade(&self.0);
        let keys = widget.connect_specific_event(WidgetEventKind::KeyPress, move |ev| {
            let mut ok = false; with_button(&w, |b| { ok = b.key_binding(&ev.event)?; Ok(()) }); ok
        })?;
        events.push((widget.clone(), scroll)); events.push((widget.clone(), keys));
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
        let v = self.get_value() + self.0.direction.get();
        let (v, more) = if v <= n.lower { (n.lower, false) } else if v > n.upper { (n.upper, false) } else { (v, true) };
        self.set_value(v)?;
        Ok(more)
    }

    fn key_binding(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let mods = ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;
        let (Some(key), 0) = (ev.get_keyval(), ev.get_state().unwrap_or(0) & mods) else { return Ok(false); };
        if POPUP_KEYS.contains(&key) { self.popup()?; return Ok(true); }
        if key == POPDOWN_KEY { self.popdown()?; return Ok(true); }
        Ok(false)
    }

    fn scroll(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let n = self.get_adjustment().snapshot();
        let step = self.get_adjustment().get_step_increment();
        let v = self.get_value();
        let next = match (ev.get_scroll_direction(), ev.get_scroll_deltas()) {
            (Some(GdkScrollDirection::Up), _) => (v + step).min(n.upper),
            (Some(GdkScrollDirection::Down), _) => (v - step).max(n.lower),
            (Some(_), _) => v,
            (None, Some(d)) => (v - d.y * step).clamp(n.lower, n.upper),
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
    if icons.first().is_none_or(String::is_empty) { return "image-missing"; }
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

#[derive(Clone)]
pub struct VolumeButton { button: ScaleButton }

impl VolumeButton {
    pub fn new(provider: Option<Rc<dyn ScaleButtonIcons>>) -> Result<Self, ToolkitError> {
        let adj = Adjustment::new(0.0, 0.0, 1.0, 0.02, 0.2, 0.0).map_err(source)?;
        let button = ScaleButton::with_class(IconSize::SMALL_TOOLBAR.0, adj, &volume_icons(true), provider)?;
        button.widget().set_constructed_type("GtkVolumeButton", "button");
        let w = button.widget();
        w.set_has_tooltip(true)?;
        let wk = Rc::downgrade(&button.0);
        w.connect_query_tooltip(move |q| {
            let Some(i) = wk.upgrade() else { return false; };
            q.tooltip.set_text(Some(&volume_tooltip(&ScaleButton(i).get_adjustment()))).is_ok()
        })?;
        let wk = Rc::downgrade(&button.0);
        button.connect_value_changed(move |_| {
            if let Some(i) = wk.upgrade() { let _ = i.button.widget().trigger_tooltip_query(); }
        });
        Ok(Self { button })
    }

    pub fn widget(&self) -> WidgetState { self.button.widget() }
    pub fn scale_button(&self) -> ScaleButton { self.button.clone() }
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

fn volume_tooltip(adj: &Adjustment) -> String {
    let n = adj.snapshot();
    if n.value < n.lower + VOLUME_EPSILON { "Muted".to_owned() }
    else if n.value >= n.upper - VOLUME_EPSILON { "Full Volume".to_owned() }
    else { format!("{} %", (100.0 * n.value / (n.upper - n.lower) + 0.5) as i32) }
}
fn volume_icons(symbolic: bool) -> Vec<String> {
    (if symbolic { &VOLUME_SYMBOLIC_ICONS } else { &VOLUME_ICONS }).iter().map(|s| (*s).to_owned()).collect()
}

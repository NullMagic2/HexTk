//! Module: hex_toolkit.color_chooser
//! Purpose: Color editors, palette choosers, dialogs, buttons, and swatches.

use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::color::{GdkRgba, HsvColor, RgbProfile};
use crate::dialog::{DialogWindow, ResponseId};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass, PropagationPhase};
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{GdkEvent, GdkEventType, GDK_BUTTON1_MASK, GDK_BUTTON3_MASK, GDK_BUTTON_PRIMARY, GDK_BUTTON_SECONDARY};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::gesture::GestureLongPress;
use crate::grid::{Grid, GridAttachment};
use crate::image::{Image, ImagePixels};
use crate::overlay::{Overlay, OverlayPositionQuery};
use crate::popover::Popover;
use crate::selection_data::{SelectionFormat, SelectionTargetEntry, SelectionTargetFlags};
use crate::signal::{HandlerId, Signal};
use crate::size_group::{SizeGroupMode, SizeGroupRegistry};
use crate::spin_button::SpinButton;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::{Button, Label, WidgetChange, WidgetDragDataReceived, WidgetDragDefaults, WidgetError, WidgetEventKind, WidgetState, WidgetStateFlags};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins};
use crate::widget_object::{OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SWATCH_W: u32 = 24;
const SWATCH_H: u32 = 16;
const CHOOSER_SWATCH: u32 = 48;
const PLANE_SIZE: u32 = 300;
const SCALE_THICK: u32 = 24;
const CHECKER_SIZE: u32 = 8;
const MARK_HALF: f64 = 1.0;
const DND_TARGET: &str = "application/x-color";
const DND_BYTES: usize = 8;
const MAX_CUSTOM: usize = 8;
const NEW_CUSTOM: GdkRgba = GdkRgba::new(0.75, 0.25, 0.25, 1.0);

const DEFAULT_PALETTE: [(&str, &str); 27] = [
    ("#ef2929", "Light Scarlet Red"), ("#cc0000", "Scarlet Red"), ("#a40000", "Dark Scarlet Red"),
    ("#fcaf3e", "Light Orange"), ("#f57900", "Orange"), ("#ce5c00", "Dark Orange"),
    ("#fce94f", "Light Butter"), ("#edd400", "Butter"), ("#c4a000", "Dark Butter"),
    ("#8ae234", "Light Chameleon"), ("#73d216", "Chameleon"), ("#4e9a06", "Dark Chameleon"),
    ("#729fcf", "Light Sky Blue"), ("#3465a4", "Sky Blue"), ("#204a87", "Dark Sky Blue"),
    ("#ad7fa8", "Light Plum"), ("#75507b", "Plum"), ("#5c3566", "Dark Plum"),
    ("#e9b96e", "Light Chocolate"), ("#c17d11", "Chocolate"), ("#8f5902", "Dark Chocolate"),
    ("#888a85", "Light Aluminum 1"), ("#555753", "Aluminum 1"), ("#2e3436", "Dark Aluminum 1"),
    ("#eeeeec", "Light Aluminum 2"), ("#d3d7cf", "Aluminum 2"), ("#babdb6", "Dark Aluminum 2"),
];
const DEFAULT_GRAYS: [(&str, &str); 9] = [
    ("#000000", "Black"), ("#2e3436", "Very Dark Gray"), ("#555753", "Darker Gray"),
    ("#888a85", "Dark Gray"), ("#babdb6", "Medium Gray"), ("#d3d7cf", "Light Gray"),
    ("#eeeeec", "Lighter Gray"), ("#f3f3f3", "Very Light Gray"), ("#ffffff", "White"),
];

fn err_src(e: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("color chooser: {e:?}"))
}
fn err_color() -> ToolkitError { ToolkitError::new(ErrorDomain::Style, ErrorKind::Style, "color chooser: invalid color") }
fn err_prop() -> ToolkitError { ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidProperty, "color chooser: invalid property") }
fn err_ctrl<E>(_: E) -> ControllerError { ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event") }

fn clamped(c: GdkRgba) -> Result<GdkRgba, ToolkitError> {
    let ch = [c.red, c.green, c.blue, c.alpha];
    if !ch.iter().all(|v| v.is_finite()) { return Err(err_color()); }
    let [r, g, b, a] = ch.map(|v| v.clamp(0.0, 1.0));
    Ok(GdkRgba::new(r, g, b, a))
}
fn scale_round(v: f64, s: f64) -> u32 { (v * s + 0.5).floor().clamp(0.0, s) as u32 }
fn rgb_of(c: GdkRgba) -> [f64; 3] { [c.red, c.green, c.blue] }
fn contrast(rgb: [f64; 3]) -> [f64; 3] {
    if rgb[0] * 0.30 + rgb[1] * 0.59 + rgb[2] * 0.11 > 0.5 { [0.0; 3] } else { [1.0; 3] }
}
fn over_checker(rgb: [f64; 3], a: f64, x: u32, y: u32) -> [f64; 3] {
    let bg = if (x / CHECKER_SIZE + y / CHECKER_SIZE) % 2 == 0 { 0.33 } else { 0.66 };
    rgb.map(|c| c * a + bg * (1.0 - a))
}
fn opaque_px(rgb: [f64; 3]) -> RgbaPixel {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    RgbaPixel::new(b(rgb[0]), b(rgb[1]), b(rgb[2]), u8::MAX)
}
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}
fn blank_surface(w: u32, h: u32) -> Result<CpuSurface, ToolkitError> {
    CpuSurface::new(PixelDimensions::new(w, h).map_err(err_src)?, RgbaPixel::TRANSPARENT).map_err(err_src)
}
fn show_surface(image: &Image, surface: CpuSurface) -> Result<(), ToolkitError> {
    image.set_from_pixels(Some(std::sync::Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)))).map_err(err_src)?;
    image.widget().queue_draw()?;
    Ok(())
}
fn show_swatch_btn(button: &Button, color: GdkRgba, use_alpha: bool) -> Result<(), ToolkitError> {
    let c = clamped(color)?;
    let a = if use_alpha { c.alpha } else { 1.0 };
    let mut s = blank_surface(SWATCH_W, SWATCH_H)?;
    for y in 0..SWATCH_H {
        for x in 0..SWATCH_W { s.set_pixel(x, y, opaque_px(over_checker(rgb_of(c), a, x, y))).map_err(err_src)?; }
    }
    let img = Image::new_from_surface(s, RgbProfile::Srgb);
    img.widget().set_visible(true)?;
    button.set_image(Some(&img))?;
    button.set_always_show_image(true)?;
    Ok(())
}
fn set_margins(w: &WidgetState, all: i16) { w.set_margins(WidgetMargins { left: all, right: all, top: all, bottom: all }); }
fn set_a11y_name(w: &WidgetState, name: &str) -> Result<(), ToolkitError> {
    w.get_accessible().map_err(err_src)?.set_name(Some(name));
    Ok(())
}
fn key_name(e: &GdkEvent) -> Option<String> { e.get_keyval().and_then(crate::keysym::keyval_name) }
fn is_popup_key(e: &GdkEvent) -> bool {
    match key_name(e).as_deref() {
        Some("Menu") => true,
        Some("F10") => e.get_state().unwrap_or(0) & crate::accelerator::ACCEL_SHIFT != 0,
        _ => false,
    }
}
fn hsv_to_rgb(c: HsvColor) -> Result<[f64; 3], ToolkitError> { crate::color::hsv_to_rgb(c).map_err(|_| err_color()) }
fn rgb_to_hsv(c: GdkRgba) -> Result<HsvColor, ToolkitError> { crate::color::rgb_to_hsv(c.red, c.green, c.blue).map_err(|_| err_color()) }
fn hex_text(c: GdkRgba) -> String {
    format!("#{:02X}{:02X}{:02X}", scale_round(c.red, 255.0), scale_round(c.green, 255.0), scale_round(c.blue, 255.0))
}
fn a11y_color_name(c: GdkRgba) -> String {
    let (r, g, b) = (scale_round(c.red, 100.0), scale_round(c.green, 100.0), scale_round(c.blue, 100.0));
    if c.alpha < 1.0 { format!("Red {r}%, Green {g}%, Blue {b}%, Alpha {}%", scale_round(c.alpha, 100.0)) }
    else { format!("Red {r}%, Green {g}%, Blue {b}%") }
}

fn drag_targets() -> Result<[SelectionTargetEntry; 1], ToolkitError> {
    Ok([SelectionTargetEntry::new(DND_TARGET, SelectionTargetFlags::new(0).map_err(err_src)?, 0).map_err(err_src)?])
}
fn drag_actions() -> GdkDragActions { GdkDragActions::new([GdkDragAction::Copy]) }

fn install_drag_source(w: &WidgetState, color: Rc<dyn Fn() -> Option<GdkRgba>>) -> Result<(), ToolkitError> {
    w.drag_source_set(GDK_BUTTON1_MASK | GDK_BUTTON3_MASK, &drag_targets()?, drag_actions()).map_err(err_src)?;
    let c1 = color.clone();
    w.connect_drag_begin(move |ev| {
        if let Some(rgba) = c1() {
            if let Ok(px) = clamped(rgba).and_then(|c| c.to_profiled(RgbProfile::Srgb).map_err(err_src)) {
                if let Ok(dims) = PixelDimensions::new(48, 32) {
                    if let Ok(surf) = CpuSurface::new(dims, px.to_pixel()) {
                        let _ = ev.context.set_icon(&Image::new_from_surface(surf, RgbProfile::Srgb), (0, 0));
                    }
                }
            }
        }
    }).map_err(err_src)?;
    w.connect_drag_data_get(move |req| {
        if let (Some(rgba), Ok(mut data)) = (color(), req.data()) {
            let mut bytes = [0u8; DND_BYTES];
            for (chunk, ch) in bytes.chunks_exact_mut(2).zip([rgba.red, rgba.green, rgba.blue, rgba.alpha]) {
                chunk.copy_from_slice(&((ch * u16::MAX as f64) as u16).to_ne_bytes());
            }
            let target = data.target().clone();
            data.set(target, SelectionFormat::Bits16, &bytes);
            let _ = req.set_data(data);
        }
    }).map_err(err_src)?;
    Ok(())
}

fn dropped_color(ev: &WidgetDragDataReceived) -> Option<GdkRgba> {
    let data = ev.data().ok()?;
    let bytes = data.data()?;
    if bytes.len() != DND_BYTES { return None; }
    let mut ch = bytes.chunks_exact(2).map(|c| f64::from(u16::from_ne_bytes([c[0], c[1]])) / u16::MAX as f64);
    Some(GdkRgba::new(ch.next()?, ch.next()?, ch.next()?, ch.next()?))
}

fn set_drop_site(w: &WidgetState, enabled: bool) -> Result<(), ToolkitError> {
    if enabled { w.drag_dest_set(WidgetDragDefaults::ALL, Some(&drag_targets()?), drag_actions()).map_err(err_src) }
    else { w.drag_dest_unset().map_err(err_src) }
}
fn connect_drop(w: &WidgetState, f: Rc<dyn Fn(GdkRgba)>) -> Result<(), ToolkitError> {
    w.connect_drag_data_received(false, move |ev| { if let Some(c) = dropped_color(ev) { f(c); } }).map_err(err_src)?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq)]
struct SettingsValues { custom_colors: Vec<GdkRgba>, selected_color: Option<GdkRgba> }

struct SettingsInner { values: RefCell<SettingsValues>, changed: Signal<&'static str> }

#[derive(Clone)]
pub struct ColorChooserSettings(Rc<SettingsInner>);

impl ColorChooserSettings {
    pub(crate) fn new_memory_internal() -> Self {
        Self(Rc::new(SettingsInner { values: RefCell::new(SettingsValues::default()), changed: Signal::new() }))
    }
    pub fn get_default() -> Self { crate::island::default_color_settings() }
    pub fn set_default(settings: &Self) { crate::island::set_default_color_settings(settings); }
    fn custom_colors(&self) -> Vec<GdkRgba> { self.0.values.borrow().custom_colors.clone() }
    fn selected_color(&self) -> Option<GdkRgba> { self.0.values.borrow().selected_color }
    fn set_custom_colors(&self, colors: &[GdkRgba]) -> Result<(), ToolkitError> {
        let colors = colors.iter().copied().map(clamped).collect::<Result<Vec<_>, _>>()?;
        self.update("custom-colors", |v| v.custom_colors = colors)
    }
    fn set_selected_color(&self, color: Option<GdkRgba>) -> Result<(), ToolkitError> {
        let color = color.map(clamped).transpose()?;
        self.update("selected-color", |v| v.selected_color = color)
    }
    fn update(&self, key: &'static str, f: impl FnOnce(&mut SettingsValues)) -> Result<(), ToolkitError> {
        let prev = self.0.values.borrow().clone();
        f(&mut self.0.values.borrow_mut());
        if *self.0.values.borrow() != prev { self.0.changed.emit(&key); }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SwatchIcon { None, Add }

struct SwatchState {
    color: Option<GdkRgba>, icon: SwatchIcon, use_alpha: bool, selectable: bool, has_menu: bool, can_drop: bool,
}

#[doc(hidden)]
pub struct SwatchInner {
    image: Image, width: u32, height: u32,
    state: RefCell<SwatchState>,
    controller: RefCell<Option<EventController>>,
    long_press: RefCell<Option<GestureLongPress>>,
    popover: RefCell<Option<Popover>>,
    activated: Signal<()>, customized: Signal<()>, selected: Signal<()>, color_changed: Signal<GdkRgba>,
}
impl Drop for SwatchInner {
    fn drop(&mut self) { if let Some(c) = self.controller.get_mut().take() { let _ = c.detach(); } }
}

#[derive(Clone)]
struct ColorSwatch(Rc<SwatchInner>);
crate::impl_rc_handle!(ColorSwatch => SwatchInner);
type WeakSwatch = crate::handle::WeakHandle<ColorSwatch>;
impl WidgetObject for ColorSwatch { fn widget_state(&self) -> WidgetState { self.0.image.widget() } }

impl ColorSwatch {
    fn new(w: u32, h: u32) -> Result<Self, ToolkitError> {
        let image = Image::new_from_surface(blank_surface(w, h)?, RgbProfile::Srgb);
        image.widget().set_constructed_type("GtkColorSwatch", "colorswatch");
        image.widget().set_can_focus(true)?;
        let s = Self(Rc::new(SwatchInner {
            image, width: w, height: h,
            state: RefCell::new(SwatchState { color: None, icon: SwatchIcon::None, use_alpha: true, selectable: true, has_menu: true, can_drop: false }),
            controller: RefCell::new(None), long_press: RefCell::new(None), popover: RefCell::new(None),
            activated: Signal::new(), customized: Signal::new(), selected: Signal::new(), color_changed: Signal::new(),
        }));
        let ctrl = EventController::with_class(&s.widget(), Rc::new(SwatchInput(s.downgrade()))).map_err(err_src)?;
        ctrl.set_propagation_phase(PropagationPhase::Target).map_err(err_src)?;
        s.0.controller.replace(Some(ctrl));
        let lp = GestureLongPress::new(&s.widget()).map_err(err_src)?;
        let weak = s.downgrade();
        lp.connect_long_pressed(move |_| { if let Some(sw) = weak.upgrade() { if sw.offers_menu() { let _ = sw.popup_menu(); } } });
        s.0.long_press.replace(Some(lp));
        let weak = s.downgrade();
        connect_drop(&s.widget(), Rc::new(move |c| { if let Some(sw) = weak.upgrade() { if sw.0.state.borrow().can_drop { let _ = sw.set_rgba(c); } } }))?;
        s.render()?;
        s.widget().set_visible(true)?;
        Ok(s)
    }
    fn downgrade(&self) -> WeakSwatch { crate::handle::RcHandle::downgrade(self) }
    fn widget(&self) -> WidgetState { self.0.image.widget() }
    fn rgba(&self) -> Option<GdkRgba> { self.0.state.borrow().color }
    fn set_rgba(&self, rgba: GdkRgba) -> Result<(), ToolkitError> {
        let rgba = clamped(rgba)?;
        let first = self.0.state.borrow_mut().color.replace(rgba).is_none();
        if first {
            let weak = self.downgrade();
            install_drag_source(&self.widget(), Rc::new(move || weak.upgrade().and_then(|s| s.rgba())))?;
        }
        self.render()?;
        self.0.color_changed.emit(&rgba);
        Ok(())
    }
    fn set_icon(&self, icon: SwatchIcon) -> Result<(), ToolkitError> { self.0.state.borrow_mut().icon = icon; self.render() }
    fn set_use_alpha(&self, v: bool) -> Result<(), ToolkitError> { self.0.state.borrow_mut().use_alpha = v; self.render() }
    fn set_selectable(&self, v: bool) { self.0.state.borrow_mut().selectable = v; }
    fn set_has_menu(&self, v: bool) { self.0.state.borrow_mut().has_menu = v; }
    fn offers_menu(&self) -> bool { let st = self.0.state.borrow(); st.color.is_some() && st.has_menu }
    fn set_can_drop(&self, v: bool) -> Result<(), ToolkitError> {
        if std::mem::replace(&mut self.0.state.borrow_mut().can_drop, v) == v { return Ok(()); }
        set_drop_site(&self.widget(), v)
    }
    fn is_selected(&self) -> bool { self.widget().get_state_flags().contains(WidgetStateFlags::SELECTED) }
    fn set_selected(&self, sel: bool) -> Result<(), ToolkitError> {
        let was = self.is_selected();
        if sel { self.widget().set_state_flags(WidgetStateFlags::SELECTED, false)?; }
        else { self.widget().unset_state_flags(WidgetStateFlags::SELECTED)?; }
        self.render()?;
        if sel && !was { self.0.selected.emit(&()); }
        Ok(())
    }
    fn primary_action(&self) -> Result<bool, ToolkitError> {
        let (has_menu, selectable) = { let st = self.0.state.borrow(); (st.has_menu, st.selectable) };
        if !has_menu { self.0.activated.emit(&()); Ok(true) }
        else if selectable && !self.is_selected() { self.set_selected(true)?; Ok(true) }
        else { Ok(false) }
    }
    fn popup_menu(&self) -> Result<Popover, ToolkitError> {
        let existing = self.0.popover.borrow().clone();
        let pop = match existing {
            Some(p) => p,
            None => {
                use crate::model_button::{ModelButton, ModelButtonValue};
                let p = Popover::new(Some(&self.widget())).map_err(err_src)?;
                let body = WidgetBox::new(BoxOrientation::Vertical, 0);
                set_margins(&body.widget(), 10);
                let item = ModelButton::new().map_err(err_src)?;
                item.set_property("text", ModelButtonValue::Text(Some("_Customize".into()))).map_err(err_src)?;
                let (weak, pw) = (self.downgrade(), p.downgrade());
                item.button().connect_clicked(move |_| {
                    if let Some(p) = pw.upgrade() { let _ = p.popdown(); }
                    if let Some(s) = weak.upgrade() { s.0.customized.emit(&()); }
                })?;
                body.pack_start(OwnedWidget::new(item), false, true, 0).map_err(err_src)?;
                body.show_all_children()?;
                body.widget().set_visible(true)?;
                p.set_child(Some(&OwnedWidget::new(body))).map_err(err_src)?;
                self.0.popover.replace(Some(p.clone()));
                p
            }
        };
        pop.popup().map_err(err_src)?;
        Ok(pop)
    }
    fn render(&self) -> Result<(), ToolkitError> {
        let (color, icon, use_alpha) = { let st = self.0.state.borrow(); (st.color, st.icon, st.use_alpha) };
        let sel = self.is_selected();
        let (w, h) = (self.0.width, self.0.height);
        let mut surf = blank_surface(w, h)?;
        let (fw, fh) = (f64::from(w), f64::from(h));
        let arm = fw.min(fh) * 0.25;
        let check = [[0.3 * fw, 0.5 * fh], [0.45 * fw, 0.65 * fh], [0.7 * fw, 0.35 * fh]];
        let mark = color.map(|c| contrast(rgb_of(c))).unwrap_or([0.2; 3]);
        for y in 0..h {
            for x in 0..w {
                let pt = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let base = color.map(|c| over_checker(rgb_of(c), if use_alpha { c.alpha } else { 1.0 }, x, y)).unwrap_or([0.85; 3]);
                let on_plus = icon == SwatchIcon::Add && (((pt[0] - fw * 0.5).abs() <= MARK_HALF && (pt[1] - fh * 0.5).abs() <= arm)
                    || ((pt[1] - fh * 0.5).abs() <= MARK_HALF && (pt[0] - fw * 0.5).abs() <= arm));
                let on_check = sel && color.is_some() && check.windows(2).any(|p| seg_dist(pt, p[0], p[1]) <= MARK_HALF);
                surf.set_pixel(x, y, opaque_px(if on_plus || on_check { mark } else { base })).map_err(err_src)?;
            }
        }
        show_surface(&self.0.image, surf)
    }
    fn key_press(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        if matches!(key_name(e).as_deref(), Some("space" | "Return" | "ISO_Enter" | "KP_Enter" | "KP_Space")) {
            let activates = { let st = self.0.state.borrow(); st.color.is_some() && st.selectable } && self.is_selected();
            if activates { self.0.activated.emit(&()); } else { self.primary_action()?; }
            return Ok(true);
        }
        if is_popup_key(e) { self.popup_menu()?; return Ok(true); }
        Ok(false)
    }
    fn button_press(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        if e.get_event_type() == GdkEventType::ButtonPress { self.widget().grab_focus()?; }
        let presses = e.get_click_count().unwrap_or(1);
        match e.get_button() {
            Some(GDK_BUTTON_PRIMARY) if presses == 1 => { self.primary_action()?; Ok(true) }
            Some(GDK_BUTTON_PRIMARY) => { self.0.activated.emit(&()); Ok(true) }
            Some(GDK_BUTTON_SECONDARY) if presses == 1 => { if self.offers_menu() { self.popup_menu()?; } Ok(true) }
            _ => Ok(false),
        }
    }
}

struct SwatchInput(WeakSwatch);
impl EventControllerClass for SwatchInput {
    fn handle_event(&self, _: &EventController, e: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(sw) = self.0.upgrade() else { return Ok(false); };
        match e.get_event_type() {
            GdkEventType::KeyPress => sw.key_press(e),
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress => sw.button_press(e),
            _ => Ok(false),
        }.map_err(err_ctrl)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum AreaKind { Plane, Hue, Alpha }

#[doc(hidden)]
pub struct AreaInner {
    kind: AreaKind, image: Image, width: u32, height: u32,
    hsv: Cell<HsvColor>, alpha: Cell<f64>, dragging: Cell<bool>,
    controller: RefCell<Option<EventController>>,
    long_press: RefCell<Option<GestureLongPress>>,
    moved: Signal<(HsvColor, f64)>, popup: Signal<()>,
}
impl Drop for AreaInner {
    fn drop(&mut self) { if let Some(c) = self.controller.get_mut().take() { let _ = c.detach(); } }
}

#[derive(Clone)]
struct ColorArea(Rc<AreaInner>);
crate::impl_rc_handle!(ColorArea => AreaInner);
type WeakArea = crate::handle::WeakHandle<ColorArea>;
impl WidgetObject for ColorArea { fn widget_state(&self) -> WidgetState { self.0.image.widget() } }

impl ColorArea {
    fn new(kind: AreaKind) -> Result<Self, ToolkitError> {
        let (w, h, name) = match kind {
            AreaKind::Plane => (PLANE_SIZE, PLANE_SIZE, "GtkColorPlane"),
            AreaKind::Hue => (SCALE_THICK, PLANE_SIZE, "GtkColorScale"),
            AreaKind::Alpha => (PLANE_SIZE, SCALE_THICK, "GtkColorScale"),
        };
        let image = Image::new_from_surface(blank_surface(w, h)?, RgbProfile::Srgb);
        image.widget().set_constructed_type(name, "widget");
        image.widget().set_can_focus(true)?;
        let a = Self(Rc::new(AreaInner {
            kind, image, width: w, height: h,
            hsv: Cell::new(HsvColor { hue: 0.0, saturation: 0.0, value: 0.0 }), alpha: Cell::new(1.0), dragging: Cell::new(false),
            controller: RefCell::new(None), long_press: RefCell::new(None), moved: Signal::new(), popup: Signal::new(),
        }));
        let weak = crate::handle::RcHandle::downgrade(&a);
        let ctrl = EventController::with_class(&a.widget(), Rc::new(AreaInput(weak.clone()))).map_err(err_src)?;
        ctrl.set_propagation_phase(PropagationPhase::Target).map_err(err_src)?;
        a.0.controller.replace(Some(ctrl));
        let lp = GestureLongPress::new(&a.widget()).map_err(err_src)?;
        lp.connect_long_pressed(move |_| { if let Some(a) = weak.upgrade() { a.0.dragging.set(false); a.0.popup.emit(&()); } });
        a.0.long_press.replace(Some(lp));
        a.render()?;
        a.widget().set_visible(true)?;
        Ok(a)
    }
    fn widget(&self) -> WidgetState { self.0.image.widget() }
    fn set_values(&self, hsv: HsvColor, alpha: f64) -> Result<(), ToolkitError> {
        self.0.hsv.set(hsv); self.0.alpha.set(alpha); self.render()
    }
    fn pointer(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(pt) = e.get_coords() else { return Ok(false); };
        let primary = e.get_button() == Some(GDK_BUTTON_PRIMARY);
        match e.get_event_type() {
            GdkEventType::ButtonPress if primary => { self.widget().grab_focus()?; self.0.dragging.set(true); }
            GdkEventType::MotionNotify if self.0.dragging.get() => {}
            GdkEventType::ButtonRelease if primary && self.0.dragging.get() => self.0.dragging.set(false),
            _ => return Ok(false),
        }
        let mut hsv = self.0.hsv.get();
        let mut alpha = self.0.alpha.get();
        let fx = (pt.x / f64::from(self.0.width.saturating_sub(1).max(1))).clamp(0.0, 1.0);
        let fy = (pt.y / f64::from(self.0.height.saturating_sub(1).max(1))).clamp(0.0, 1.0);
        match self.0.kind {
            AreaKind::Plane => { hsv.saturation = fx; hsv.value = 1.0 - fy; }
            AreaKind::Hue => hsv.hue = 1.0 - fy,
            AreaKind::Alpha => alpha = fx,
        }
        self.0.moved.emit(&(hsv, alpha));
        Ok(true)
    }
    fn key_press(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        if is_popup_key(e) { self.0.popup.emit(&()); return Ok(true); }
        let Some(name) = key_name(e) else { return Ok(false); };
        let step = if e.get_state().unwrap_or(0) & crate::accelerator::ACCEL_ALT != 0 { 0.1 } else { 0.01 };
        let (mut hsv, mut alpha) = (self.0.hsv.get(), self.0.alpha.get());
        let name = name.trim_start_matches("KP_");
        if self.0.kind == AreaKind::Plane {
            match name {
                "Up" => hsv.value = (hsv.value + step).min(1.0),
                "Down" => hsv.value = (hsv.value - step).max(0.0),
                "Left" => hsv.saturation = (hsv.saturation - step).max(0.0),
                "Right" => hsv.saturation = (hsv.saturation + step).min(1.0),
                _ => return Ok(false),
            }
        } else {
            let cur = if self.0.kind == AreaKind::Hue { hsv.hue } else { alpha };
            let next = match name {
                "Up" | "Right" => cur + 0.01, "Down" | "Left" => cur - 0.01,
                "Page_Up" | "Prior" => cur + 0.1, "Page_Down" | "Next" => cur - 0.1,
                "Home" => 0.0, "End" => 1.0, _ => return Ok(false),
            }.clamp(0.0, 1.0);
            if self.0.kind == AreaKind::Hue { hsv.hue = next; } else { alpha = next; }
        }
        self.0.moved.emit(&(hsv, alpha));
        Ok(true)
    }
    fn render(&self) -> Result<(), ToolkitError> {
        let (w, h, hsv, alpha) = (self.0.width, self.0.height, self.0.hsv.get(), self.0.alpha.get());
        let cur = hsv_to_rgb(hsv)?;
        let marker = contrast(cur);
        let (sw, sh) = (f64::from(w.saturating_sub(1).max(1)), f64::from(h.saturating_sub(1).max(1)));
        let mx = match self.0.kind { AreaKind::Plane => Some(hsv.saturation * sw), AreaKind::Alpha => Some(alpha * sw), AreaKind::Hue => None };
        let my = match self.0.kind { AreaKind::Plane => Some((1.0 - hsv.value) * sh), AreaKind::Hue => Some((1.0 - hsv.hue) * sh), AreaKind::Alpha => None };
        let mut surf = blank_surface(w, h)?;
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (f64::from(x) / sw, f64::from(y) / sh);
                let base = match self.0.kind {
                    AreaKind::Plane => hsv_to_rgb(HsvColor { hue: hsv.hue, saturation: fx, value: 1.0 - fy })?,
                    AreaKind::Hue => hsv_to_rgb(HsvColor { hue: 1.0 - fy, saturation: 1.0, value: 1.0 })?,
                    AreaKind::Alpha => over_checker(cur, fx, x, y),
                };
                let near = |p: Option<f64>, c: u32| p.is_some_and(|p| (f64::from(c) - p).abs() <= MARK_HALF);
                surf.set_pixel(x, y, opaque_px(if near(mx, x) || near(my, y) { marker } else { base })).map_err(err_src)?;
            }
        }
        show_surface(&self.0.image, surf)
    }
}

struct AreaInput(WeakArea);
impl EventControllerClass for AreaInput {
    fn handle_event(&self, _: &EventController, e: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(a) = self.0.upgrade() else { return Ok(false); };
        match e.get_event_type() {
            GdkEventType::KeyPress => a.key_press(e),
            GdkEventType::GrabBroken => { a.0.dragging.set(false); Ok(true) }
            _ => a.pointer(e),
        }.map_err(err_ctrl)
    }
    fn reset(&self, _: &EventController) -> Result<(), ControllerError> {
        if let Some(a) = self.0.upgrade() { a.0.dragging.set(false); }
        Ok(())
    }
}

struct EditorPopup { body: WidgetBox, focus: SpinButton, area: ColorArea }

#[doc(hidden)]
pub struct EditorInner {
    overlay: Overlay, swatch: ColorSwatch, entry: Entry,
    plane: ColorArea, hue: ColorArea, alpha_area: ColorArea,
    spins: [SpinButton; 4], popups: [EditorPopup; 3],
    hsv: Cell<HsvColor>, alpha: Cell<f64>,
    syncing: Cell<bool>, text_changed: Cell<bool>, current_popup: Cell<Option<usize>>,
    changed: Signal<GdkRgba>,
}

#[derive(Clone)]
struct ColorEditor(Rc<EditorInner>);
crate::impl_rc_handle!(ColorEditor => EditorInner);
type WeakEditor = crate::handle::WeakHandle<ColorEditor>;

impl WidgetObject for ColorEditor {
    fn widget_state(&self) -> WidgetState { self.0.overlay.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.overlay.show_all_children() }
}

impl ColorEditor {
    fn new() -> Result<Self, ToolkitError> {
        let (plane, hue, alpha_area) = (ColorArea::new(AreaKind::Plane)?, ColorArea::new(AreaKind::Hue)?, ColorArea::new(AreaKind::Alpha)?);
        let swatch = ColorSwatch::new(CHOOSER_SWATCH, CHOOSER_SWATCH)?;
        swatch.widget().set_name(Some("editor-color-sample"))?;
        swatch.set_selectable(false); swatch.set_has_menu(false); swatch.widget().set_can_focus(false)?;
        let entry = Entry::new("").map_err(err_src)?;
        entry.set_width_chars(8);
        entry.widget().set_visible(true)?;
        let mk_spin = |u: f64| -> Result<SpinButton, ToolkitError> {
            let adj = Adjustment::new(0.0, 0.0, u, 1.0, 10.0, 0.0).map_err(err_src)?;
            let sp = SpinButton::new(Some(adj), 1.0, 0).map_err(err_src)?;
            sp.widget().set_visible(true)?;
            Ok(sp)
        };
        let spins = [mk_spin(100.0)?, mk_spin(100.0)?, mk_spin(360.0)?, mk_spin(100.0)?];
        let mk_pop = |items: &[(&str, &SpinButton)], area: &ColorArea| -> Result<EditorPopup, ToolkitError> {
            let body = WidgetBox::new(BoxOrientation::Horizontal, 6);
            set_margins(&body.widget(), 12);
            body.widget().set_no_show_all(true)?;
            body.widget().get_style_context().map_err(err_src)?.add_class("popover").map_err(err_src)?;
            for (t, sp) in items {
                let lbl = Label::new(*t); lbl.widget().set_visible(true)?;
                body.pack_start(OwnedWidget::new(lbl), false, true, 0).map_err(err_src)?;
                body.pack_start(OwnedWidget::new((*sp).clone()), false, true, 0).map_err(err_src)?;
            }
            Ok(EditorPopup { body, focus: items[0].1.clone(), area: area.clone() })
        };
        let popups = [mk_pop(&[("S", &spins[0]), ("V", &spins[1])], &plane)?, mk_pop(&[("H", &spins[2])], &hue)?, mk_pop(&[("A", &spins[3])], &alpha_area)?];
        let grid = Grid::new();
        grid.set_row_spacing(12); grid.set_column_spacing(12);
        for (obj, l, t) in [
            (OwnedWidget::new(swatch.clone()), 0, 0), (OwnedWidget::new(entry.clone()), 1, 0),
            (OwnedWidget::new(hue.clone()), 0, 1), (OwnedWidget::new(plane.clone()), 1, 1),
            (OwnedWidget::new(alpha_area.clone()), 1, 2),
        ] {
            grid.attach_object(obj, GridAttachment::new(l, t, 1, 1).map_err(err_src)?).map_err(err_src)?;
        }
        grid.widget().set_visible(true)?;
        let overlay = Overlay::new();
        overlay.widget().set_constructed_type("GtkColorEditor", "box");
        overlay.add(&OwnedWidget::new(grid)).map_err(err_src)?;
        for p in &popups { overlay.add_overlay(&OwnedWidget::new(p.body.clone())).map_err(err_src)?; }
        let ed = Self(Rc::new(EditorInner {
            overlay, swatch, entry, plane, hue, alpha_area, spins, popups,
            hsv: Cell::new(HsvColor { hue: 0.0, saturation: 0.0, value: 0.0 }), alpha: Cell::new(1.0),
            syncing: Cell::new(false), text_changed: Cell::new(false), current_popup: Cell::new(None), changed: Signal::new(),
        }));
        ed.connect_parts()?;
        ed.synchronize()?;
        Ok(ed)
    }
    fn downgrade(&self) -> WeakEditor { crate::handle::RcHandle::downgrade(self) }
    fn widget(&self) -> WidgetState { self.0.overlay.widget() }

    fn connect_parts(&self) -> Result<(), ToolkitError> {
        for (i, area) in [&self.0.plane, &self.0.hue, &self.0.alpha_area].into_iter().enumerate() {
            let (w1, w2) = (self.downgrade(), self.downgrade());
            area.0.moved.connect(move |(h, a)| { if let Some(ed) = w1.upgrade() { let _ = ed.set_hsva(*h, *a); } });
            area.0.popup.connect(move |_| { if let Some(ed) = w2.upgrade() { let _ = ed.popup_edit(i); } });
        }
        for (i, sp) in self.0.spins.iter().enumerate() {
            let (w1, w2) = (self.downgrade(), self.downgrade());
            sp.connect_value_changed(move |_| {
                if let Some(ed) = w1.upgrade() { if !ed.0.syncing.get() { let _ = ed.spin_changed(i); } }
            });
            sp.widget().connect_specific_event(WidgetEventKind::KeyPress, move |ev| {
                let esc = key_name(&ev.event).as_deref() == Some("Escape");
                if esc { if let Some(ed) = w2.upgrade() { let _ = ed.dismiss_popup(); } }
                esc
            })?;
        }
        let (w1, w2, w3, w4, w5) = (self.downgrade(), self.downgrade(), self.downgrade(), self.downgrade(), self.downgrade());
        self.0.entry.connect_activate(move |_| { if let Some(ed) = w1.upgrade() { let _ = ed.entry_apply(); } });
        self.0.entry.widget().connect_specific_event(WidgetEventKind::FocusOut, move |_| {
            if let Some(ed) = w2.upgrade() { let _ = ed.entry_apply(); }
            false
        })?;
        self.0.entry.editable().connect_text_changed(move |_| {
            if let Some(ed) = w3.upgrade() { if !ed.0.syncing.get() { ed.0.text_changed.set(true); } }
        });
        self.0.overlay.connect_get_child_position(move |q| w4.upgrade().map_or(Ok(None), |ed| ed.popup_position(q)));
        self.widget().connect_mapping_changed(move |ch| {
            if !ch.current { if let Some(ed) = w5.upgrade() { let _ = ed.dismiss_popup(); } }
        })?;
        Ok(())
    }

    fn get_rgba(&self) -> Result<GdkRgba, ToolkitError> {
        let [r, g, b] = hsv_to_rgb(self.0.hsv.get())?;
        Ok(GdkRgba::new(r, g, b, self.0.alpha.get()))
    }
    fn set_rgba(&self, rgba: GdkRgba) -> Result<(), ToolkitError> {
        let c = clamped(rgba)?;
        self.set_hsva(rgb_to_hsv(c)?, c.alpha)
    }
    fn set_use_alpha(&self, v: bool) -> Result<(), ToolkitError> {
        self.0.alpha_area.widget().set_visible(v)?;
        self.0.swatch.set_use_alpha(v)
    }
    fn set_hsva(&self, hsv: HsvColor, alpha: f64) -> Result<(), ToolkitError> {
        hsv_to_rgb(hsv)?;
        if !alpha.is_finite() { return Err(err_color()); }
        let unchanged = self.0.hsv.get() == hsv && self.0.alpha.get() == alpha;
        self.0.hsv.set(hsv); self.0.alpha.set(alpha.clamp(0.0, 1.0));
        if unchanged { return Ok(()); }
        self.synchronize()?;
        self.0.changed.emit(&self.get_rgba()?);
        Ok(())
    }
    fn synchronize(&self) -> Result<(), ToolkitError> {
        if self.0.syncing.replace(true) { return Ok(()); }
        let res = (|| -> Result<(), ToolkitError> {
            let (hsv, a) = (self.0.hsv.get(), self.0.alpha.get());
            for area in [&self.0.plane, &self.0.hue, &self.0.alpha_area] { area.set_values(hsv, a)?; }
            for (sp, v) in self.0.spins.iter().zip([hsv.saturation * 100.0, hsv.value * 100.0, hsv.hue * 360.0, a * 100.0]) {
                sp.set_value(v).map_err(err_src)?;
            }
            let rgba = self.get_rgba()?;
            self.0.swatch.set_rgba(rgba)?;
            self.0.entry.set_text(&hex_text(rgba)).map_err(err_src)?;
            self.0.text_changed.set(false);
            Ok(())
        })();
        self.0.syncing.set(false);
        res
    }
    fn spin_changed(&self, i: usize) -> Result<(), ToolkitError> {
        let (mut hsv, mut a, v) = (self.0.hsv.get(), self.0.alpha.get(), self.0.spins[i].value());
        match i { 0 => hsv.saturation = v / 100.0, 1 => hsv.value = v / 100.0, 2 => hsv.hue = v / 360.0, _ => a = v / 100.0 }
        self.set_hsva(hsv, a)
    }
    fn entry_apply(&self) -> Result<(), ToolkitError> {
        if !self.0.text_changed.get() { return Ok(()); }
        if let Ok(mut c) = GdkRgba::parse(&self.0.entry.get_text().map_err(err_src)?) {
            c.alpha = self.0.alpha.get();
            self.set_rgba(c)?;
        }
        self.0.text_changed.set(false);
        self.synchronize()
    }
    fn popup_edit(&self, i: usize) -> Result<(), ToolkitError> {
        let Some(pop) = self.0.popups.get(i) else { return Err(err_prop()); };
        if self.0.current_popup.get() == Some(i) { return self.dismiss_popup(); }
        self.dismiss_popup()?;
        self.0.current_popup.set(Some(i));
        pop.body.show_all_children()?;
        pop.body.widget().set_visible(true)?;
        pop.focus.widget().grab_focus()?;
        self.widget().queue_resize()?;
        Ok(())
    }
    fn dismiss_popup(&self) -> Result<(), ToolkitError> {
        let Some(i) = self.0.current_popup.take() else { return Ok(()); };
        let pop = &self.0.popups[i];
        pop.body.widget().set_visible(false)?;
        if pop.area.widget().is_drawable() { pop.area.widget().grab_focus()?; }
        Ok(())
    }
    fn popup_position(&self, q: &OverlayPositionQuery) -> Result<Option<PixelRect>, ToolkitError> {
        let inv = |_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "overlay: invalid position");
        let (Some(i), Some(obj)) = (self.0.current_popup.get(), q.object.upgrade()) else { return Ok(None); };
        let pop = &self.0.popups[i];
        if !obj.widget_state().shares_state_with(&pop.body.widget()) { return Ok(None); }
        let (_, nat) = pop.body.widget().get_preferred_size().map_err(inv)?;
        let (w, h) = (i64::from(nat.width), i64::from(nat.height));
        let (ox, oy) = pop.area.widget().translate_coordinates(&self.widget(), 0, 0).map_err(inv)?.unwrap_or((0, 0));
        let (x, y) = match i {
            0 => (i64::from(ox), i64::from(oy) - h - 6),
            1 => (i64::from(ox) - w - 6, i64::from(oy) + ((1.0 - self.0.hsv.get().hue) * f64::from(PLANE_SIZE)) as i64 - h / 2),
            _ => (i64::from(ox) + (self.0.alpha.get() * f64::from(PLANE_SIZE)) as i64 - w / 2, i64::from(oy) - h - 6),
        };
        let r = q.reference;
        PixelRect::new(
            r.x() + x.clamp(0, (i64::from(r.width()) - w).max(0)),
            r.y() + y.clamp(0, (i64::from(r.height()) - h).max(0)),
            nat.width.max(0) as u32, nat.height.max(0) as u32,
        ).map(Some).map_err(inv)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorChooserChange { pub rgba: GdkRgba, pub property: &'static str }

#[derive(Clone, Debug)]
pub enum ColorControlValue { Rgba(GdkRgba), Bool(bool), String(Option<String>) }

struct PaletteEntry { swatches: Vec<ColorSwatch>, body: WidgetBox, admission: WidgetBoxChildId }
struct CustomSwatch { swatch: ColorSwatch, admission: WidgetBoxChildId }
struct ChooserState {
    use_alpha: bool, has_default_palette: bool,
    palettes: Vec<PaletteEntry>, custom: Vec<CustomSwatch>, current: Option<ColorSwatch>,
}

#[doc(hidden)]
pub struct ChooserInner {
    body: WidgetBox, palette: WidgetBox, custom_box: WidgetBox, add_button: ColorSwatch,
    editor: ColorEditor, settings: ColorChooserSettings,
    state: RefCell<ChooserState>, changed: Signal<ColorChooserChange>, activated: Signal<GdkRgba>,
}
impl Drop for ChooserInner { fn drop(&mut self) { self.body.widget().destroy(); } }

#[derive(Clone)]
pub struct ColorChooser(Rc<ChooserInner>);
crate::impl_rc_handle!(ColorChooser => ChooserInner);
pub type WeakColorChooser = crate::handle::WeakHandle<ColorChooser>;

impl WidgetObject for ColorChooser {
    fn widget_state(&self) -> WidgetState { self.0.body.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
}

impl ColorChooser {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_settings(&ColorChooserSettings::get_default()) }

    pub fn with_settings(settings: &ColorChooserSettings) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.widget().set_constructed_type("GtkColorChooserWidget", "colorchooser");
        let palette = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.pack_start(OwnedWidget::new(palette.clone()), false, true, 0).map_err(err_src)?;
        let custom_box = WidgetBox::new(BoxOrientation::Horizontal, 4);
        custom_box.widget().set_margin_top(12);
        palette.pack_end(OwnedWidget::new(custom_box.clone()), false, false, 0).map_err(err_src)?;
        let custom_label = Label::new("Custom");
        custom_label.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
        palette.pack_end(OwnedWidget::new(custom_label), false, false, 0).map_err(err_src)?;
        let add_button = ColorSwatch::new(CHOOSER_SWATCH, CHOOSER_SWATCH)?;
        add_button.widget().set_name(Some("add-color-button"))?;
        set_a11y_name(&add_button.widget(), "Custom color")?;
        add_button.set_icon(SwatchIcon::Add)?; add_button.set_selectable(false); add_button.set_has_menu(false);
        custom_box.pack_start(OwnedWidget::new(add_button.clone()), false, false, 0).map_err(err_src)?;
        let editor = ColorEditor::new()?;
        editor.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        editor.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(err_src)?;
        body.pack_start(OwnedWidget::new(editor.clone()), false, true, 0).map_err(err_src)?;
        let sg = SizeGroupRegistry::new().create_group(SizeGroupMode::Both).map_err(err_src)?;
        sg.add_widget(&palette.widget()).map_err(err_src)?;
        sg.add_widget(&editor.widget()).map_err(err_src)?;
        let chooser = Self(Rc::new(ChooserInner {
            body, palette, custom_box, add_button, editor, settings: settings.clone(),
            state: RefCell::new(ChooserState { use_alpha: true, has_default_palette: false, palettes: Vec::new(), custom: Vec::new(), current: None }),
            changed: Signal::new(), activated: Signal::new(),
        }));
        fn parse_pal(es: &[(&str, &'static str)]) -> Result<(Vec<GdkRgba>, Vec<&'static str>), ToolkitError> {
            Ok((es.iter().map(|(s, _)| GdkRgba::parse(s).map_err(err_src)).collect::<Result<Vec<_>, _>>()?, es.iter().map(|(_, n)| *n).collect()))
        }
        let (c1, n1) = parse_pal(&DEFAULT_PALETTE)?;
        chooser.add_palette_named(BoxOrientation::Vertical, 3, &c1, &n1)?;
        let (c2, n2) = parse_pal(&DEFAULT_GRAYS)?;
        chooser.add_palette_named(BoxOrientation::Horizontal, DEFAULT_GRAYS.len(), &c2, &n2)?;
        chooser.0.state.borrow_mut().has_default_palette = true;
        let (w1, w2, w3) = (Rc::downgrade(&chooser.0), Rc::downgrade(&chooser.0), Rc::downgrade(&chooser.0));
        chooser.0.add_button.0.activated.connect(move |_| {
            if let Some(i) = w1.upgrade() { let ch = ColorChooser(i); let _ = ch.0.editor.set_rgba(NEW_CUSTOM).and_then(|()| ch.show_editor_page(true)); }
        });
        chooser.0.editor.0.changed.connect(move |_| {
            if let Some(i) = w2.upgrade() { let ch = ColorChooser(i); if ch.editor_visible() { ch.notify("rgba"); } }
        });
        for c in settings.custom_colors().into_iter().take(MAX_CUSTOM) { chooser.append_custom(c)?; }
        chooser.0.body.show_all_children()?;
        chooser.0.editor.show_all_children()?;
        chooser.0.editor.widget().set_visible(false)?;
        chooser.0.editor.widget().set_no_show_all(true)?;
        if let Some(c) = settings.selected_color() { chooser.set_rgba(c)?; }
        chooser.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) { if let Some(i) = w3.upgrade() { i.changed.disconnect_all(); i.activated.disconnect_all(); } }
        })?;
        Ok(chooser)
    }

    fn connect_swatch(&self, sw: &ColorSwatch, custom: bool) {
        let (w1, h1) = (Rc::downgrade(&self.0), Rc::downgrade(&sw.0));
        sw.0.activated.connect(move |_| {
            if let (Some(i), Some(s)) = (w1.upgrade(), h1.upgrade()) {
                if let Some(c) = ColorSwatch(s).rgba() { if let Ok(c) = clamped(c) { ColorChooser(i).0.activated.emit(&c); } }
            }
        });
        let (w2, h2) = (Rc::downgrade(&self.0), Rc::downgrade(&sw.0));
        sw.0.customized.connect(move |_| {
            if let (Some(i), Some(s)) = (w2.upgrade(), h2.upgrade()) {
                let ch = ColorChooser(i);
                if let Some(c) = ColorSwatch(s).rgba() { let _ = ch.0.editor.set_rgba(c); }
                let _ = ch.show_editor_page(true);
            }
        });
        let (w3, h3) = (Rc::downgrade(&self.0), Rc::downgrade(&sw.0));
        sw.0.selected.connect(move |_| {
            if let (Some(i), Some(s)) = (w3.upgrade(), h3.upgrade()) { let _ = ColorChooser(i).select_swatch(&ColorSwatch(s)); }
        });
        if custom {
            let w4 = Rc::downgrade(&self.0);
            sw.0.color_changed.connect(move |_| { if let Some(i) = w4.upgrade() { let _ = ColorChooser(i).save_custom(); } });
        }
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakColorChooser { crate::handle::RcHandle::downgrade(self) }
    fn editor_visible(&self) -> bool { self.0.editor.widget().is_visible() }
    fn use_alpha(&self) -> bool { self.0.state.borrow().use_alpha }
    fn notify(&self, property: &'static str) { self.0.changed.emit(&ColorChooserChange { rgba: self.get_rgba(), property }); }

    pub fn get_rgba(&self) -> GdkRgba {
        let mut c = if self.editor_visible() { self.0.editor.get_rgba().unwrap_or(GdkRgba::new(1.0, 1.0, 1.0, 1.0)) }
        else { self.0.state.borrow().current.as_ref().and_then(ColorSwatch::rgba).unwrap_or(GdkRgba::new(1.0, 1.0, 1.0, 1.0)) };
        if !self.use_alpha() { c.alpha = 1.0; }
        c
    }

    pub fn set_rgba(&self, color: GdkRgba) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let color = clamped(color)?;
        let ua = self.use_alpha();
        let all: Vec<ColorSwatch> = {
            let st = self.0.state.borrow();
            st.palettes.iter().flat_map(|p| p.swatches.iter()).chain(st.custom.iter().map(|c| &c.swatch)).cloned().collect()
        };
        for sw in all {
            if let Some(mut ex) = sw.rgba() {
                if !ua { ex.alpha = color.alpha; }
                if ex == color { return self.select_swatch(&sw); }
            }
        }
        self.add_custom_color(color)
    }

    fn select_swatch(&self, sw: &ColorSwatch) -> Result<(), ToolkitError> {
        let prev = {
            let mut st = self.0.state.borrow_mut();
            if st.current.as_ref().is_some_and(|c| Rc::ptr_eq(&c.0, &sw.0)) { return Ok(()); }
            st.current.replace(sw.clone())
        };
        if let Some(p) = prev { p.set_selected(false)?; }
        sw.set_selected(true)?;
        let c = sw.rgba();
        self.0.settings.set_selected_color(c)?;
        match (self.editor_visible(), c) {
            (true, Some(c)) => self.0.editor.set_rgba(c),
            _ => { self.notify("rgba"); Ok(()) }
        }
    }

    fn mk_custom(&self, c: GdkRgba) -> Result<ColorSwatch, ToolkitError> {
        let sw = ColorSwatch::new(CHOOSER_SWATCH, CHOOSER_SWATCH)?;
        sw.set_rgba(c)?; sw.set_use_alpha(self.use_alpha())?; sw.set_can_drop(true)?;
        self.connect_swatch(&sw, true);
        Ok(sw)
    }
    fn append_custom(&self, c: GdkRgba) -> Result<(), ToolkitError> {
        let sw = self.mk_custom(c)?;
        let admission = self.0.custom_box.pack_start(OwnedWidget::new(sw.clone()), false, false, 0).map_err(err_src)?;
        self.0.state.borrow_mut().custom.push(CustomSwatch { swatch: sw, admission });
        self.refresh_custom_names()
    }
    fn add_custom_color(&self, c: GdkRgba) -> Result<(), ToolkitError> {
        let retired = {
            let mut st = self.0.state.borrow_mut();
            if st.custom.len() >= MAX_CUSTOM {
                let last = st.custom.len() - 1;
                let idx = if last > 0 && st.current.as_ref().is_some_and(|cur| Rc::ptr_eq(&cur.0, &st.custom[last].swatch.0)) { last - 1 } else { last };
                Some(st.custom.remove(idx))
            } else { None }
        };
        if let Some(r) = retired { self.0.custom_box.remove(r.admission).map_err(err_src)?; r.swatch.widget().destroy(); }
        let sw = self.mk_custom(c)?;
        let admission = self.0.custom_box.pack_start(OwnedWidget::new(sw.clone()), false, false, 0).map_err(err_src)?;
        self.0.custom_box.reorder_child(admission, 1).map_err(err_src)?;
        self.0.state.borrow_mut().custom.insert(0, CustomSwatch { swatch: sw.clone(), admission });
        self.refresh_custom_names()?;
        self.select_swatch(&sw)?;
        self.save_custom()
    }
    fn refresh_custom_names(&self) -> Result<(), ToolkitError> {
        let sws: Vec<_> = self.0.state.borrow().custom.iter().map(|c| c.swatch.clone()).collect();
        for (i, sw) in sws.iter().enumerate() {
            if let Some(c) = sw.rgba() { set_a11y_name(&sw.widget(), &format!("Custom color {}: {}", i + 1, a11y_color_name(c)))?; }
        }
        Ok(())
    }
    fn save_custom(&self) -> Result<(), ToolkitError> {
        let colors: Vec<_> = self.0.state.borrow().custom.iter().filter_map(|c| c.swatch.rgba()).collect();
        self.0.settings.set_custom_colors(&colors)
    }
    fn show_editor_page(&self, show: bool) -> Result<(), ToolkitError> {
        self.0.palette.widget().set_visible(!show)?;
        self.0.editor.widget().set_visible(show)?;
        self.notify("show-editor");
        Ok(())
    }
    fn set_editor_visible(&self, vis: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if vis {
            let c = self.0.state.borrow().current.as_ref().and_then(ColorSwatch::rgba).unwrap_or(NEW_CUSTOM);
            self.0.editor.set_rgba(c)?;
        }
        self.show_editor_page(vis)
    }

    pub fn set_use_alpha(&self, ua: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.use_alpha() == ua { return Ok(()); }
        self.0.state.borrow_mut().use_alpha = ua;
        self.0.editor.set_use_alpha(ua)?;
        let sws: Vec<_> = {
            let st = self.0.state.borrow();
            st.palettes.iter().flat_map(|p| p.swatches.iter()).chain(st.custom.iter().map(|c| &c.swatch)).cloned().collect()
        };
        for sw in sws { sw.set_use_alpha(ua)?; }
        self.notify("use-alpha");
        Ok(())
    }

    pub fn get_property(&self, name: &str) -> Result<ColorControlValue, ToolkitError> {
        match name {
            "rgba" => Ok(ColorControlValue::Rgba(self.get_rgba())),
            "use-alpha" => Ok(ColorControlValue::Bool(self.use_alpha())),
            "show-editor" => Ok(ColorControlValue::Bool(self.editor_visible())),
            _ => Err(err_prop()),
        }
    }
    pub fn set_property(&self, name: &str, val: ColorControlValue) -> Result<(), ToolkitError> {
        match (name, val) {
            ("rgba", ColorControlValue::Rgba(c)) => self.set_rgba(c),
            ("use-alpha", ColorControlValue::Bool(v)) => self.set_use_alpha(v),
            ("show-editor", ColorControlValue::Bool(v)) => self.set_editor_visible(v),
            _ => Err(err_prop()),
        }
    }

    pub fn add_palette(&self, orient: BoxOrientation, per_line: usize, colors: Option<&[GdkRgba]>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.state.borrow().has_default_palette {
            self.remove_palettes()?;
            self.0.state.borrow_mut().has_default_palette = false;
        }
        let Some(colors) = colors else { return self.remove_palettes(); };
        let colors = colors.iter().copied().map(clamped).collect::<Result<Vec<_>, _>>()?;
        self.add_palette_named(orient, per_line, &colors, &[])
    }
    fn remove_palettes(&self) -> Result<(), ToolkitError> {
        let retired = {
            let mut st = self.0.state.borrow_mut();
            let ret = std::mem::take(&mut st.palettes);
            if st.current.as_ref().is_some_and(|cur| ret.iter().any(|p| p.swatches.iter().any(|s| Rc::ptr_eq(&s.0, &cur.0)))) {
                st.current = None;
            }
            ret
        };
        for p in retired { self.0.palette.remove(p.admission).map_err(err_src)?; p.body.widget().destroy(); }
        Ok(())
    }
    fn add_palette_named(&self, orient: BoxOrientation, per_line: usize, colors: &[GdkRgba], names: &[&str]) -> Result<(), ToolkitError> {
        if per_line == 0 { return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "color chooser: invalid palette")); }
        let (stack_o, ls, ss) = if orient == BoxOrientation::Horizontal { (BoxOrientation::Vertical, 4, 2) } else { (BoxOrientation::Horizontal, 2, 4) };
        let body = WidgetBox::new(stack_o, ss);
        body.widget().set_margin_bottom(12);
        let ua = self.use_alpha();
        let mut swatches = Vec::new();
        for (li, chunk) in colors.chunks(per_line).enumerate() {
            let line = WidgetBox::new(orient, ls);
            for (off, &rgba) in chunk.iter().enumerate() {
                let sw = ColorSwatch::new(CHOOSER_SWATCH, CHOOSER_SWATCH)?;
                sw.set_rgba(rgba)?; sw.set_use_alpha(ua)?;
                let name = names.get(li * per_line + off).map(|s| (*s).to_owned()).unwrap_or_else(|| a11y_color_name(rgba));
                set_a11y_name(&sw.widget(), &name)?;
                self.connect_swatch(&sw, false);
                line.pack_start(OwnedWidget::new(sw.clone()), false, false, 0).map_err(err_src)?;
                swatches.push(sw);
            }
            body.pack_start(OwnedWidget::new(line), false, false, 0).map_err(err_src)?;
        }
        body.show_all_children()?; body.widget().set_visible(true)?;
        let admission = self.0.palette.pack_start(OwnedWidget::new(body.clone()), false, false, 0).map_err(err_src)?;
        self.0.state.borrow_mut().palettes.push(PaletteEntry { swatches, body, admission });
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&ColorChooserChange) => [0.changed];
        pub connect connect_color_activated(&GdkRgba) => [0.activated];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.changed.disconnect(id) || self.0.activated.disconnect(id) }
}

#[derive(Clone)]
pub struct ColorChooserDialog { dialog: DialogWindow, chooser: ColorChooser }

impl ColorChooserDialog {
    pub fn new(title: Option<&str>, parent: Option<&Window>) -> Result<Self, ToolkitError> {
        let settings = parent.map(|p| p.widget().bound_settings()).transpose().map_err(err_src)?.flatten();
        let env = parent.map(Window::environment);
        let dialog = DialogWindow::with_preferences(title, None, env.as_ref(), settings.as_ref()).map_err(err_src)?;
        let win = dialog.window();
        win.widget().set_constructed_type("GtkColorChooserDialog", "window");
        win.set_resizable(false);
        win.set_transient_for(parent).map_err(err_src)?;
        let chooser = ColorChooser::new()?;
        chooser.widget().set_visible(true)?;
        dialog.get_content_area().pack_start(OwnedWidget::new(chooser.clone()), true, true, 0).map_err(err_src)?;
        dialog.add_button("_Cancel", ResponseId::CANCEL).map_err(err_src)?;
        dialog.add_button("_Select", ResponseId::OK).map_err(err_src)?;
        dialog.set_default_response(ResponseId::OK).map_err(err_src)?;
        let wc = chooser.downgrade();
        dialog.connect_response(move |(_, r)| {
            if *r == ResponseId::OK { if let Some(ch) = wc.upgrade() { let _ = ch.set_rgba(ch.get_rgba()); } }
        });
        let (wd, wc2) = (dialog.downgrade(), chooser.downgrade());
        chooser.connect_color_activated(move |_| {
            if let (Some(d), Some(ch)) = (wd.upgrade(), wc2.upgrade()) {
                let _ = ch.set_rgba(ch.get_rgba()).and_then(|()| d.response(ResponseId::OK).map_err(err_src));
            }
        });
        let wc3 = chooser.downgrade();
        win.widget().connect_mapping_changed(move |ch| {
            if ch.current { if let Some(c) = wc3.upgrade() { let _ = c.set_editor_visible(false); } }
        })?;
        Ok(Self { dialog, chooser })
    }
    pub fn dialog(&self) -> DialogWindow { self.dialog.clone() }
    pub fn window(&self) -> Window { self.dialog.window() }
    pub fn chooser(&self) -> ColorChooser { self.chooser.clone() }
    pub fn get_rgba(&self) -> GdkRgba { self.chooser.get_rgba() }
    pub fn set_rgba(&self, c: GdkRgba) -> Result<(), ToolkitError> { self.chooser.set_rgba(c) }
    pub fn set_use_alpha(&self, v: bool) -> Result<(), ToolkitError> { self.chooser.set_use_alpha(v) }
    pub fn get_property(&self, name: &str) -> Result<ColorControlValue, ToolkitError> { self.chooser.get_property(name) }
    pub fn set_property(&self, name: &str, val: ColorControlValue) -> Result<(), ToolkitError> { self.chooser.set_property(name, val) }
    pub fn connect_changed(&self, f: impl Fn(&ColorChooserChange) + 'static) -> HandlerId { self.chooser.connect_changed(f) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.chooser.disconnect(id) || self.dialog.disconnect(id) }
}

impl WidgetObject for ColorChooserDialog {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.dialog.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.dialog.forall_children() }
}

struct ButtonState { rgba: GdkRgba, use_alpha: bool, title: Option<String>, show_editor: bool, editor: Option<ColorChooserDialog> }
struct ColorButtonInner {
    button: Button, state: RefCell<ButtonState>,
    color_set: Signal<GdkRgba>, changed: Signal<ColorChooserChange>,
}
impl Drop for ColorButtonInner {
    fn drop(&mut self) {
        if let Some(ed) = self.state.get_mut().editor.take() { ed.window().widget().destroy(); }
        self.button.widget().destroy();
    }
}

#[derive(Clone)]
pub struct ColorButton(Rc<ColorButtonInner>);

impl WidgetObject for ColorButton {
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        WidgetActivationConnection::for_button(&self.button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.button.show_all_children() }
}

impl ColorButton {
    pub fn new() -> Result<Self, ToolkitError> {
        let btn = Self(Rc::new(ColorButtonInner {
            button: Button::new(""),
            state: RefCell::new(ButtonState {
                rgba: GdkRgba::new(0.0, 0.0, 0.0, 1.0), use_alpha: false,
                title: Some("Pick a Color".into()), show_editor: false, editor: None,
            }),
            color_set: Signal::new(), changed: Signal::new(),
        }));
        btn.widget().set_constructed_type("GtkColorButton", "button");
        let (w1, w2, w3, w4) = (Rc::downgrade(&btn.0), Rc::downgrade(&btn.0), Rc::downgrade(&btn.0), Rc::downgrade(&btn.0));
        btn.0.button.connect_clicked(move |_| { if let Some(i) = w1.upgrade() { let _ = ColorButton(i).open_editor(); } })?;
        btn.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) { if let Some(i) = w2.upgrade() { i.color_set.disconnect_all(); i.changed.disconnect_all(); } }
        })?;
        install_drag_source(&btn.widget(), Rc::new(move || w3.upgrade().map(|i| i.state.borrow().rgba)))?;
        set_drop_site(&btn.widget(), true)?;
        connect_drop(&btn.widget(), Rc::new(move |rgba| {
            if let Some(i) = w4.upgrade() { let _ = ColorButton(i).accept_color_from(rgba, None); }
        }))?;
        btn.refresh_swatch()?;
        Ok(btn)
    }

    pub fn widget(&self) -> WidgetState { self.0.button.widget().clone() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn get_rgba(&self) -> GdkRgba { self.0.state.borrow().rgba }
    pub fn get_title(&self) -> Option<String> { self.0.state.borrow().title.clone() }
    fn use_alpha(&self) -> bool { self.0.state.borrow().use_alpha }
    fn show_editor(&self) -> bool { self.0.state.borrow().show_editor }
    fn notify(&self, property: &'static str) { self.0.changed.emit(&ColorChooserChange { rgba: self.get_rgba(), property }); }
    fn refresh_swatch(&self) -> Result<(), ToolkitError> {
        let (c, ua) = { let st = self.0.state.borrow(); (st.rgba, st.use_alpha) };
        show_swatch_btn(&self.0.button, c, ua)
    }

    pub fn get_property(&self, name: &str) -> Result<ColorControlValue, ToolkitError> {
        match name {
            "rgba" => Ok(ColorControlValue::Rgba(self.get_rgba())),
            "title" => Ok(ColorControlValue::String(self.get_title())),
            "use-alpha" => Ok(ColorControlValue::Bool(self.use_alpha())),
            "show-editor" => Ok(ColorControlValue::Bool(self.show_editor())),
            _ => Err(err_prop()),
        }
    }
    pub fn set_property(&self, name: &str, val: ColorControlValue) -> Result<(), ToolkitError> {
        match (name, val) {
            ("rgba", ColorControlValue::Rgba(c)) => self.set_rgba(c),
            ("title", ColorControlValue::String(t)) => self.set_title(t.as_deref()),
            ("use-alpha", ColorControlValue::Bool(v)) => self.set_use_alpha(v),
            ("show-editor", ColorControlValue::Bool(v)) => {
                self.widget().ensure_live()?;
                if std::mem::replace(&mut self.0.state.borrow_mut().show_editor, v) != v { self.notify("show-editor"); }
                Ok(())
            }
            _ => Err(err_prop()),
        }
    }

    pub fn set_rgba(&self, rgba: GdkRgba) -> Result<(), ToolkitError> {
        clamped(rgba)?; self.widget().ensure_live()?;
        self.0.state.borrow_mut().rgba = rgba;
        self.refresh_swatch()?;
        self.notify("rgba");
        Ok(())
    }
    pub fn set_use_alpha(&self, ua: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.use_alpha() == ua { return Ok(()); }
        self.0.state.borrow_mut().use_alpha = ua;
        self.refresh_swatch()?;
        self.notify("use-alpha");
        Ok(())
    }
    pub fn set_title(&self, title: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if title.is_some_and(|t| t.contains('\0')) {
            return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "color chooser: invalid title"));
        }
        self.0.state.borrow_mut().title = title.map(str::to_owned);
        if let Some(ed) = self.0.state.borrow().editor.clone() { ed.window().set_title(title).map_err(err_src)?; }
        self.notify("title");
        Ok(())
    }

    pub fn editor_window(&self) -> Option<ColorChooserDialog> { self.0.state.borrow().editor.clone() }

    pub fn open_editor(&self) -> Result<ColorChooserDialog, ToolkitError> {
        self.widget().ensure_interactive()?;
        let existing = self.0.state.borrow().editor.clone().filter(|e| !e.window().widget().is_destroyed());
        let ed = match existing {
            Some(e) => e,
            None => {
                let parent = self.widget().containing_window()?;
                let ed = ColorChooserDialog::new(self.get_title().as_deref(), parent.as_ref())?;
                if let Some(p) = &parent { ed.window().inherit_modality(p).map_err(err_src)?; }
                let (w, wc) = (Rc::downgrade(&self.0), ed.chooser().downgrade());
                ed.dialog().connect_response(move |(d, r)| {
                    if let Some(i) = w.upgrade() {
                        if *r == ResponseId::OK {
                            if let Some(ch) = wc.upgrade() { let _ = ColorButton(i).accept_color_from(ch.get_rgba(), Some(&d.window())); }
                        } else if *r == ResponseId::CANCEL { let _ = d.window().widget().set_visible(false); }
                    }
                });
                let ww = ed.window().downgrade();
                ed.window().widget().connect_specific_event(WidgetEventKind::Delete, move |_| {
                    if let Some(win) = ww.upgrade() { let _ = win.widget().set_visible(false); }
                    true
                })?;
                self.0.state.borrow_mut().editor = Some(ed.clone());
                ed
            }
        };
        ed.chooser.set_editor_visible(self.show_editor())?;
        ed.set_use_alpha(self.use_alpha())?;
        ed.set_rgba(self.get_rgba())?;
        ed.window().widget().set_visible(true)?;
        Ok(ed)
    }

    fn accept_color_from(&self, rgba: GdkRgba, win: Option<&Window>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let rgba = clamped(rgba)?;
        self.0.state.borrow_mut().rgba = rgba;
        self.refresh_swatch()?;
        if let Some(w) = win { w.widget().set_visible(false)?; }
        self.0.color_set.emit(&rgba);
        self.notify("rgba");
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_color_set(&GdkRgba) => [0.color_set];
        pub connect connect_changed(&ColorChooserChange) => [0.changed];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.color_set.disconnect(id) || self.0.changed.disconnect(id) }
}

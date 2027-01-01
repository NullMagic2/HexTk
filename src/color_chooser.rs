//! Module: hex_toolkit.color_chooser
//! Purpose: Color editors, palette choosers, dialogs, buttons, and swatches.

mod fan;
pub use fan::ColorFan;
mod dial;
mod artwork;
mod editor;
pub use editor::ColorEditor;
mod palette;
mod swatch;
pub use palette::{ColorPalette, PlusPosition};
pub use swatch::{ColorSwatch, SwatchShape};
use crate::box_layout::BoxOrientation;
use crate::color::{GdkRgba, HsvColor, RgbProfile};
use crate::dialog::{DialogWindow, ResponseId};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass, PropagationPhase};
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{GdkEvent, GdkEventType, GDK_BUTTON1_MASK, GDK_BUTTON3_MASK, GDK_BUTTON_PRIMARY};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::image::{Image, ImagePixels};
use crate::label_decoration::SectionHeading;
use crate::selection_data::{SelectionFormat, SelectionTargetEntry, SelectionTargetFlags};
use crate::signal::{HandlerId, Signal};
use crate::spin_button::SpinButton;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::{Button, Label, WidgetChange, WidgetDragDataReceived, WidgetDragDefaults, WidgetError, WidgetEventKind, WidgetState, WidgetStateFlags};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_object::{OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CHOOSER_SWATCH: u32 = 52;
const SWATCH_GAP: i16 = 8;
const ROW_GAP: i16 = 10;
fn swatch_spacing(axis: BoxOrientation) -> i16 {
    if axis == BoxOrientation::Horizontal { SWATCH_GAP } else { ROW_GAP }
}
const COLUMNS: usize = 8;
const CHECKER_SIZE: u32 = 8;
const DND_TARGET: &str = "application/x-color";
const DND_BYTES: usize = 8;
const MAX_CUSTOM: usize = COLUMNS - 1;
const NEW_CUSTOM: GdkRgba = GdkRgba::new(0.75, 0.25, 0.25, 1.0);

const DEFAULT_PALETTE: [(&str, &str); COLUMNS * 4] = [
    ("#ff9692", "Light red"), ("#ffbf83", "Light orange"), ("#ffe77c", "Light yellow"), ("#90edab", "Light green"),
    ("#78e6e2", "Light teal"), ("#85cafa", "Light blue"), ("#c799ff", "Light violet"), ("#ff9dda", "Light pink"),
    ("#ff343e", "Red"), ("#ff8800", "Orange"), ("#ffc000", "Yellow"), ("#26ce12", "Green"),
    ("#00c7bb", "Teal"), ("#0879ed", "Blue"), ("#8b31ff", "Violet"), ("#ff38a4", "Pink"),
    ("#b51120", "Dark red"), ("#bf5700", "Dark orange"), ("#cc9700", "Dark yellow"), ("#19962c", "Dark green"),
    ("#009586", "Dark teal"), ("#0054b8", "Dark blue"), ("#601ac2", "Dark violet"), ("#a21472", "Dark pink"),
    ("#ffffff", "White"), ("#e2e3eb", "Pale gray"), ("#c5c6cb", "Light gray"), ("#a3a3a5", "Gray"),
    ("#808080", "Medium gray"), ("#5e5e60", "Dark gray"), ("#383942", "Charcoal"), ("#000000", "Black"),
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
fn set_a11y_name(w: &WidgetState, name: &str) -> Result<(), ToolkitError> {
    w.get_accessible().map_err(err_src)?.set_name(Some(name));
    Ok(())
}
fn key_name(e: &GdkEvent) -> Option<String> { e.get_keyval().and_then(crate::keysym::keyval_name) }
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

fn install_drag_source(w: &WidgetState, buttons: u32, color: Rc<dyn Fn() -> Option<GdkRgba>>) -> Result<(), ToolkitError> {
    w.drag_source_set(buttons, &drag_targets()?, drag_actions()).map_err(err_src)?;
    let c1 = color.clone();
    w.connect_drag_begin(move |ev| {
        if let Some(rgba) = c1()
            && let Ok(px) = clamped(rgba).and_then(|c| c.to_profiled(RgbProfile::Srgb).map_err(err_src))
                && let Ok(dims) = PixelDimensions::new(48, 32)
                    && let Ok(surf) = CpuSurface::new(dims, px.to_pixel()) {
                        let _ = ev.context.set_icon(&Image::new_from_surface(surf, RgbProfile::Srgb), (0, 0));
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
    body: WidgetBox, palette: WidgetBox, custom_box: WidgetBox, add_face: Rc<palette::AddFace>,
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
        let heading = |text: &str| {
            let title = SectionHeading::new(text);
            title.widget().set_size_request(-1, 26);
            title.widget().set_margin_bottom(ROW_GAP);
            title.into_owned_widget()
        };
        palette.pack_start(heading("Palette"), false, true, 0)?;
        let custom_box = WidgetBox::new(BoxOrientation::Horizontal, SWATCH_GAP);
        custom_box.widget().set_margin_top(14);
        custom_box.widget().set_margin_bottom(4);
        palette.pack_end(OwnedWidget::new(custom_box.clone()), false, true, 0)?;
        palette.pack_end(heading("Custom colors"), false, true, 0)?;
        let (add_button, add_face) = ColorPalette::add_button("Add custom color", CHOOSER_SWATCH)?;
        custom_box.pack_end(OwnedWidget::new(add_button.clone()), false, false, 0)?;
        let editor = ColorEditor::new()?;
        editor.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        editor.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(err_src)?;
        body.pack_start(OwnedWidget::new(editor.clone()), false, true, 0).map_err(err_src)?;
        let chooser = Self(Rc::new(ChooserInner {
            body, palette, custom_box, add_face, editor, settings: settings.clone(),
            state: RefCell::new(ChooserState { use_alpha: true, has_default_palette: false, palettes: Vec::new(), custom: Vec::new(), current: None }),
            changed: Signal::new(), activated: Signal::new(),
        }));
        let colors = DEFAULT_PALETTE.iter().map(|(s, _)| GdkRgba::parse(s).map_err(err_src)).collect::<Result<Vec<_>, _>>()?;
        let names = DEFAULT_PALETTE.map(|(_, name)| name);
        chooser.add_palette_named(BoxOrientation::Horizontal, COLUMNS, &colors, &names)?;
        chooser.0.state.borrow_mut().has_default_palette = true;
        let (w1, w2, w3) = (Rc::downgrade(&chooser.0), Rc::downgrade(&chooser.0), Rc::downgrade(&chooser.0));
        add_button.connect_clicked(move |_| {
            if let Some(i) = w1.upgrade() { let _ = ColorChooser(i).set_editor_visible(true); }
        })?;
        chooser.0.editor.connect_changed(move |_| {
            if let Some(i) = w2.upgrade() { let ch = ColorChooser(i); if ch.editor_visible() { ch.notify("rgba"); } }
        });
        for c in settings.custom_colors().into_iter().take(MAX_CUSTOM) { chooser.append_custom(c)?; }
        // The chooser owns page visibility, including when an ancestor calls show_all.
        chooser.0.palette.widget().show_all()?;
        chooser.0.palette.widget().set_no_show_all(true)?;
        chooser.0.editor.widget().set_visible(false)?;
        chooser.0.editor.widget().set_no_show_all(true)?;
        if let Some(c) = settings.selected_color() { chooser.set_rgba(c)?; }
        chooser.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) && let Some(i) = w3.upgrade() { i.changed.disconnect_all(); i.activated.disconnect_all(); }
        })?;
        Ok(chooser)
    }

    fn connect_swatch(&self, sw: &ColorSwatch, custom: bool) {
        let (w1, h1) = (Rc::downgrade(&self.0), sw.downgrade());
        sw.connect_activated(move |_| {
            if let (Some(i), Some(s)) = (w1.upgrade(), h1.upgrade()) { i.activated.emit(&s.get_rgba()); }
        });
        let (w3, h3) = (Rc::downgrade(&self.0), sw.downgrade());
        sw.connect_selected(move |_| {
            if let (Some(i), Some(s)) = (w3.upgrade(), h3.upgrade()) { let _ = ColorChooser(i).select_swatch(&s); }
        });
        if custom {
            let w4 = Rc::downgrade(&self.0);
            sw.connect_color_changed(move |_| { if let Some(i) = w4.upgrade() { let _ = ColorChooser(i).save_custom(); } });
        }
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    fn swatches(&self) -> Vec<ColorSwatch> {
        let st = self.0.state.borrow();
        st.palettes.iter().flat_map(|p| &p.swatches).chain(st.custom.iter().map(|c| &c.swatch)).cloned().collect()
    }
    /// The same outline is used for presets, custom colors and the add button.
    pub fn shape(&self) -> SwatchShape { self.0.add_face.shape.get() }
    pub fn set_shape(&self, shape: SwatchShape) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.add_face.shape.replace(shape) != shape {
            for sw in self.swatches() { sw.set_group_shape(shape); }
            if !self.editor_visible() { self.0.palette.widget().queue_draw()?; }
        }
        Ok(())
    }
    pub fn downgrade(&self) -> WeakColorChooser { crate::handle::RcHandle::downgrade(self) }
    pub fn editor(&self) -> ColorEditor { self.0.editor.clone() }
    pub fn editor_visible(&self) -> bool { self.0.editor.widget().is_visible() }
    fn use_alpha(&self) -> bool { self.0.state.borrow().use_alpha }
    fn notify(&self, property: &'static str) { self.0.changed.emit(&ColorChooserChange { rgba: self.get_rgba(), property }); }

    pub fn get_rgba(&self) -> GdkRgba {
        let mut c = if self.editor_visible() { self.0.editor.get_rgba() }
        else { self.0.state.borrow().current.as_ref().map(ColorSwatch::get_rgba).unwrap_or(GdkRgba::new(1.0, 1.0, 1.0, 1.0)) };
        if !self.use_alpha() { c.alpha = 1.0; }
        c
    }

    pub fn set_rgba(&self, color: GdkRgba) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let color = clamped(color)?;
        let ua = self.use_alpha();
        let existing = {
            let st = self.0.state.borrow();
            st.palettes.iter().flat_map(|p| &p.swatches)
                .chain(st.custom.iter().map(|c| &c.swatch))
                .find(|sw| {
                    let c = sw.get_rgba();
                    rgb_of(c) == rgb_of(color) && (!ua || c.alpha == color.alpha)
                })
                .cloned()
        };
        if let Some(sw) = existing { return self.select_swatch(&sw); }
        self.add_custom_color(color)
    }

    fn select_swatch(&self, sw: &ColorSwatch) -> Result<(), ToolkitError> {
        let prev = {
            let mut st = self.0.state.borrow_mut();
            if st.current.as_ref().is_some_and(|c| c.widget().shares_state_with(&sw.widget())) { return Ok(()); }
            st.current.replace(sw.clone())
        };
        if let Some(p) = prev { p.set_selected(false)?; }
        sw.set_selected(true)?;
        let c = sw.get_rgba();
        self.0.settings.set_selected_color(Some(c))?;
        if self.editor_visible() { self.0.editor.set_rgba(c) }
        else { self.notify("rgba"); Ok(()) }
    }

    fn mk_custom(&self, c: GdkRgba) -> Result<ColorSwatch, ToolkitError> {
        let sw = ColorSwatch::new(c)?;
        sw.set_shape(self.shape())?; sw.set_use_alpha(self.use_alpha())?; sw.set_can_drop(true)?;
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
                let idx = if last > 0 && st.current.as_ref().is_some_and(|cur| cur.widget().shares_state_with(&st.custom[last].swatch.widget())) { last - 1 } else { last };
                Some(st.custom.remove(idx))
            } else { None }
        };
        if let Some(r) = retired { self.0.custom_box.remove(r.admission).map_err(err_src)?; r.swatch.widget().destroy(); }
        let sw = self.mk_custom(c)?;
        let admission = self.0.custom_box.pack_start(OwnedWidget::new(sw.clone()), false, false, 0).map_err(err_src)?;
        self.0.custom_box.reorder_child(admission, 0).map_err(err_src)?;
        self.0.state.borrow_mut().custom.insert(0, CustomSwatch { swatch: sw.clone(), admission });
        self.refresh_custom_names()?;
        self.select_swatch(&sw)?;
        self.save_custom()
    }
    fn refresh_custom_names(&self) -> Result<(), ToolkitError> {
        let sws: Vec<_> = self.0.state.borrow().custom.iter().map(|c| c.swatch.clone()).collect();
        for (i, sw) in sws.iter().enumerate() {
            set_a11y_name(&sw.widget(), &format!("Custom color {}: {}", i + 1, a11y_color_name(sw.get_rgba())))?;
        }
        Ok(())
    }
    fn save_custom(&self) -> Result<(), ToolkitError> {
        let colors: Vec<_> = self.0.state.borrow().custom.iter().map(|c| c.swatch.get_rgba()).collect();
        self.0.settings.set_custom_colors(&colors)
    }
    fn show_editor_page(&self, show: bool) -> Result<(), ToolkitError> {
        self.0.palette.widget().set_visible(!show)?;
        self.0.editor.widget().set_visible(show)?;
        self.notify("show-editor");
        Ok(())
    }
    pub fn set_editor_visible(&self, vis: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.editor_visible() == vis { return Ok(()); }
        if vis {
            let c = self.0.state.borrow().current.as_ref().map(ColorSwatch::get_rgba).unwrap_or(NEW_CUSTOM);
            self.0.editor.begin(c, rgb_to_hsv(c)?)?;
        }
        self.show_editor_page(vis)
    }

    pub fn set_use_alpha(&self, ua: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.use_alpha() == ua { return Ok(()); }
        self.0.state.borrow_mut().use_alpha = ua;
        self.0.editor.set_use_alpha(ua)?;
        for sw in self.swatches() { sw.set_use_alpha(ua)?; }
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
            if st.current.as_ref().is_some_and(|cur| ret.iter().any(|p| p.swatches.iter().any(|s| s.widget().shares_state_with(&cur.widget())))) {
                st.current = None;
            }
            ret
        };
        for p in retired { self.0.palette.remove(p.admission).map_err(err_src)?; p.body.widget().destroy(); }
        Ok(())
    }
    fn add_palette_named(&self, orient: BoxOrientation, per_line: usize, colors: &[GdkRgba], names: &[&str]) -> Result<(), ToolkitError> {
        if per_line == 0 { return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "color chooser: invalid palette")); }
        let stack_o = if orient == BoxOrientation::Horizontal { BoxOrientation::Vertical } else { BoxOrientation::Horizontal };
        let body = WidgetBox::new(stack_o, swatch_spacing(stack_o));
        body.widget().set_margin_bottom(16);
        let ua = self.use_alpha();
        let mut swatches = Vec::new();
        for (li, chunk) in colors.chunks(per_line).enumerate() {
            let line = WidgetBox::new(orient, swatch_spacing(orient));
            for (off, &rgba) in chunk.iter().enumerate() {
                let sw = ColorSwatch::new(rgba)?;
                sw.set_shape(self.shape())?; sw.set_use_alpha(ua)?;
                let name = names.get(li * per_line + off).map(|s| (*s).to_owned()).unwrap_or_else(|| a11y_color_name(rgba));
                set_a11y_name(&sw.widget(), &name)?;
                self.connect_swatch(&sw, false);
                line.pack_start(OwnedWidget::new(sw.clone()), false, false, 0).map_err(err_src)?;
                swatches.push(sw);
            }
            body.pack_start(OwnedWidget::new(line), false, false, 0).map_err(err_src)?;
        }
        body.widget().show_all()?;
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
        let dialog = DialogWindow::with_preferences(title.or(Some("Choose a color")), None, env.as_ref(), settings.as_ref()).map_err(err_src)?;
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
            if *r == ResponseId::OK && let Some(ch) = wc.upgrade() {
                if ch.editor_visible() { let _ = ch.0.editor.apply_entries(); }
                let _ = ch.set_rgba(ch.get_rgba());
            }
        });
        let wd = dialog.downgrade();
        chooser.connect_color_activated(move |_| {
            if let Some(d) = wd.upgrade() { let _ = d.response(ResponseId::OK); }
        });
        Ok(Self { dialog, chooser })
    }
    pub fn dialog(&self) -> DialogWindow { self.dialog.clone() }
    pub fn window(&self) -> Window { self.dialog.window() }
    pub fn chooser(&self) -> ColorChooser { self.chooser.clone() }
    pub fn shape(&self) -> SwatchShape { self.chooser.shape() }
    pub fn set_shape(&self, shape: SwatchShape) -> Result<(), ToolkitError> { self.chooser.set_shape(shape) }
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
/// Compact color picker styles available on the native ColorButton.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorButtonVariant {
    #[default]
    Dial,
    /// Saturation and brightness square with a vertical hue strip.
    Square,
}

struct ColorButtonInner {
    variant: ColorButtonVariant,
    dial: dial::Dial,
    button: Button, state: RefCell<ButtonState>,
    color_set: Signal<GdkRgba>, changed: Signal<ColorChooserChange>,
}
impl Drop for ColorButtonInner {
    fn drop(&mut self) {
        if let Some(ed) = self.state.get_mut().editor.take() { ed.window().widget().destroy(); }
        self.button.widget().destroy();
    }
}

/// Drag the rim or strip for hue, or the center or square for saturation and brightness.
/// Double-click or press Enter or Space to open the chooser. Arrow keys adjust hue
/// (left/right) and brightness (up/down). Shift + left/right adjusts saturation.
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
        Self::with_variant(ColorButtonVariant::Dial)
    }

    pub fn with_variant(variant: ColorButtonVariant) -> Result<Self, ToolkitError> {
        let btn = Self(Rc::new(ColorButtonInner {
            variant,
            button: Button::new_empty(),
            dial: Default::default(),
            state: RefCell::new(ButtonState {
                rgba: GdkRgba::new(0.0, 0.0, 0.0, 1.0), use_alpha: false,
                title: Some("Choose a color".into()), show_editor: variant == ColorButtonVariant::Square, editor: None,
            }),
            color_set: Signal::new(), changed: Signal::new(),
        }));
        btn.widget().set_constructed_type("GtkColorButton", "button");
        let (w1, w2, w3, w4) = (Rc::downgrade(&btn.0), Rc::downgrade(&btn.0), Rc::downgrade(&btn.0), Rc::downgrade(&btn.0));
        btn.0.button.connect_clicked(move |_| { if let Some(i) = w1.upgrade() { let _ = ColorButton(i).open_editor(); } })?;
        btn.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) && let Some(i) = w2.upgrade() { i.color_set.disconnect_all(); i.changed.disconnect_all(); }
        })?;
        // Primary dragging edits the color. Secondary dragging exports the color.
        install_drag_source(&btn.widget(), GDK_BUTTON3_MASK, Rc::new(move || w3.upgrade().map(|i| i.state.borrow().rgba)))?;
        set_drop_site(&btn.widget(), true)?;
        connect_drop(&btn.widget(), Rc::new(move |rgba| {
            if let Some(i) = w4.upgrade() { let _ = ColorButton(i).accept_color_from(rgba, None); }
        }))?;
        btn.install_dial()?;
        Ok(btn)
    }

    pub fn widget(&self) -> WidgetState { self.0.button.widget().clone() }
    pub fn variant(&self) -> ColorButtonVariant { self.0.variant }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn get_rgba(&self) -> GdkRgba { self.0.state.borrow().rgba }
    pub fn get_title(&self) -> Option<String> { self.0.state.borrow().title.clone() }
    fn use_alpha(&self) -> bool { self.0.state.borrow().use_alpha }
    fn show_editor(&self) -> bool { self.0.state.borrow().show_editor }
    fn notify(&self, property: &'static str) { self.0.changed.emit(&ColorChooserChange { rgba: self.get_rgba(), property }); }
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
        self.widget().ensure_live()?;
        let rgba = clamped(rgba)?;
        let old = self.get_rgba();
        if old == rgba { return Ok(()); }
        let mut hsv = rgb_to_hsv(rgba)?;
        // Gray has no hue and black has no saturation. Remember the user's last choices.
        if hsv.saturation == 0.0 { hsv.hue = self.0.dial.hsv.get().hue; }
        if hsv.value == 0.0 { hsv.saturation = self.0.dial.hsv.get().saturation; }
        self.update_dial(hsv, rgba)
    }
    pub fn set_use_alpha(&self, ua: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.use_alpha() == ua { return Ok(()); }
        self.0.state.borrow_mut().use_alpha = ua;
        if self.variant() == ColorButtonVariant::Dial && self.get_rgba().alpha < 1.0 { self.widget().queue_draw()?; }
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
        ed.set_use_alpha(self.use_alpha())?;
        // Seed the editor directly. Opening a preview must not add a custom swatch.
        let edit = self.show_editor();
        ed.chooser.show_editor_page(edit)?;
        if edit {
            ed.chooser.0.editor.begin(self.get_rgba(), self.0.dial.hsv.get())?;
        } else {
            ed.set_rgba(self.get_rgba())?;
        }
        ed.window().widget().set_visible(true)?;
        Ok(ed)
    }

    fn accept_color_from(&self, rgba: GdkRgba, win: Option<&Window>) -> Result<(), ToolkitError> {
        self.set_rgba(rgba)?;
        if let Some(w) = win { w.widget().set_visible(false)?; }
        self.0.color_set.emit(&self.get_rgba());
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_color_set(&GdkRgba) => [0.color_set];
        pub connect connect_changed(&ColorChooserChange) => [0.changed];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.color_set.disconnect(id) || self.0.changed.disconnect(id) }
}

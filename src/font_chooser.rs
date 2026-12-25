//! Module: hex_toolkit.font_chooser
//! Purpose: Font catalogs, chooser widgets, dialogs, and font buttons.

use crate::action::{WidgetActionGroup, WidgetActionParameter, WidgetActionState};
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::cell_renderer::CellRendererText;
use crate::check_button::{CheckButton, WeakCheckButton};
use crate::color::{ProfiledColor, RgbProfile};
use crate::column_store::{ColumnListStore, ColumnType, ColumnValue};
use crate::css::CssProvider;
use crate::dialog::{DialogWindow, ResponseId};
use crate::drawing_area::{DrawingArea, DrawingAreaDrawControl};
use crate::editable::EditableBuffer;
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{EventController, EventControllerClass};
use crate::font::{Font, FontNameLanguage};
use crate::frame::FrameShadowType;
use crate::gdk_event::{GdkEvent, GdkEventType, GDK_BUTTON_SECONDARY};
use crate::grid::{Grid, GridAttachment};
use crate::icon_set::IconSize;
use crate::image::Image;
use crate::radio_button::RadioButton;
use crate::scale::{Scale, ScalePosition};
use crate::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use crate::search_entry::SearchEntry;
use crate::settings::Settings;
use crate::signal::{HandlerId, Signal};
use crate::spin_button::SpinButton;
use crate::stack::Stack;
use crate::system_fonts::{SystemFontIndex, DEFAULT_SANS_FAMILY};
use crate::text_attributes::{
    append_font_features, canonical_language, TextAttributeFontProvider, TextAttributeKey,
    TextFontDescription, TextFontDescriptionValue, TextFontStretch, TextFontStyle,
    TextFontVariant, TextTagStyle, TextTagValue, TEXT_FONT_SCALE,
};
use crate::text_run::{
    MissingGlyphPolicy, ShapedTextRun, ShapedTextRunOptions, TextFontFallback, TextShapeDirection,
    TextShapeFeature, TextShapingConfig,
};
use crate::tree_path::TreePath;
use crate::tree_view::TreeView;
use crate::tree_view_column::{TreeColumnSizing, TreeViewColumn};
use crate::vector_path::{FlattenOptions, PathPoint};
use crate::vector_render::VectorFill;
use crate::widget::{
    Button, Label, LabelAttribute, LabelAttributes, LabelRenderServices, WidgetChange, WidgetError,
    WidgetEventKind, WidgetState,
};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_object::{
    OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetObject,
};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

const MIN_SIZE: f64 = 1.0;
const MAX_SIZE: f64 = (i32::MAX / TEXT_FONT_SCALE) as f64;
const DEF_SIZE: f64 = 10.0;
const DEF_PREVIEW: &str = "The quick brown fox jumps over the lazy dog.";
const MAX_WEIGHT: i32 = 1000;
const STYLE_MISMATCH: u32 = MAX_WEIGHT as u32 + 1;
const PREVIEW_MARGIN: f64 = 4.0;
const CSS_PRIORITY: u32 = 600;
const DEF_CHOOSER_FONT: &str = "Sans 10";
const DEF_BUTTON_FONT: &str = "Sans 12";
const TWEAK_ACTION: &str = "tweak";
const SLIDER_SIZES: &[i32] = &[6, 8, 9, 10, 11, 12, 13, 14, 16, 20, 24, 36, 48, 72];
const FACE_FIELDS: [TextAttributeKey; 5] = [
    TextAttributeKey::Family, TextAttributeKey::Style, TextAttributeKey::Variant,
    TextAttributeKey::Weight, TextAttributeKey::Stretch,
];
const CSS_WEIGHTS: &[(i32, i32)] = &[
    (100, 100), (200, 200), (300, 300), (350, 300), (380, 400), (400, 400),
    (500, 500), (600, 600), (700, 700), (800, 800), (900, 900), (1000, 900),
];

#[derive(Clone)]
pub struct FontChooserBodyError(Rc<dyn std::error::Error>);
impl FontChooserBodyError {
    pub fn error(&self) -> &(dyn std::error::Error + 'static) { self.0.as_ref() }
}
impl fmt::Debug for FontChooserBodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(self.error(), f) }
}
impl fmt::Display for FontChooserBodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(self.error(), f) }
}
impl std::error::Error for FontChooserBodyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { Some(self.error()) }
}

fn body_err(e: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("font chooser: body: {:?}", FontChooserBodyError(Rc::new(e))))
}
fn valid_text(t: &str) -> Result<(), ToolkitError> {
    if t.contains('\0') { Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidText, "font chooser: invalid text")) }
    else { Ok(()) }
}
fn err_no_font() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::NotFound, "font chooser: no font") }
fn err_desc() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::Io, "font chooser: invalid description") }
fn err_unsup() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "font chooser: unsupported") }
fn trim_fam(s: &str) -> &str { s.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}') }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FontFamily { name: String }
impl FontFamily { pub fn name(&self) -> &str { &self.name } }

#[derive(Clone)]
enum FaceFont {
    Loaded(Arc<Font>),
    Installed { index: &'static SystemFontIndex, face: usize, substitute: Arc<Font> },
}

#[derive(Clone)]
pub struct FontFace { family: FontFamily, name: String, description: TextFontDescription, font: FaceFont }

pub(crate) fn style_distance(c: &TextFontDescription, w: &TextFontDescription) -> u32 {
    u32::from(c.style != w.style) * STYLE_MISMATCH + c.weight.abs_diff(w.weight) + u32::from(c.stretch != w.stretch) * STYLE_MISMATCH
}

impl FontFace {
    pub fn new(font: Arc<Font>, desc: TextFontDescription, name: &str) -> Result<Self, ToolkitError> {
        Self::with_font(FaceFont::Loaded(font), desc, name)
    }
    pub(crate) fn installed(index: &'static SystemFontIndex, face: usize, substitute: Arc<Font>, desc: TextFontDescription, name: &str) -> Result<Self, ToolkitError> {
        Self::with_font(FaceFont::Installed { index, face, substitute }, desc, name)
    }
    fn with_font(font: FaceFont, desc: TextFontDescription, name: &str) -> Result<Self, ToolkitError> {
        valid_text(name)?;
        let description = TextFontDescriptionValue::from_description(desc)?.description;
        if !(0..=MAX_WEIGHT).contains(&description.weight) { return Err(err_desc()); }
        let fam = description.family.as_ref().filter(|f| !f.is_empty()).ok_or_else(err_desc)?;
        valid_text(fam)?;
        Ok(Self { family: FontFamily { name: fam.clone() }, name: name.to_owned(), description, font })
    }
    pub fn family(&self) -> &FontFamily { &self.family }
    pub fn name(&self) -> &str { &self.name }
    pub fn description(&self) -> TextFontDescription { self.description.clone() }
    pub fn font(&self) -> Arc<Font> {
        match &self.font {
            FaceFont::Loaded(f) => f.clone(),
            FaceFont::Installed { index, face, substitute } => index.face_font(*face).unwrap_or_else(|| substitute.clone()),
        }
    }
    pub(crate) fn style_distance(&self, wanted: &TextFontDescription) -> u32 { style_distance(&self.description, wanted) }
    fn desc_val(&self) -> Result<TextFontDescriptionValue, ToolkitError> { Ok(TextFontDescriptionValue::new(self.description(), &FACE_FIELDS)?) }
}

struct FontMapCatalog {
    faces: Vec<FontFace>,
    installed: Option<&'static SystemFontIndex>,
    families: HashMap<String, Vec<usize>>,
}
impl FontMapCatalog {
    fn new(faces: Vec<FontFace>, installed: Option<&'static SystemFontIndex>) -> Self {
        let mut families: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in faces.iter().enumerate() { families.entry(f.family.name.to_ascii_lowercase()).or_default().push(i); }
        Self { faces, installed, families }
    }
    fn family(&self, name: &str) -> &[usize] {
        self.families.get(&trim_fam(name).to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }
}

#[derive(Clone)]
pub struct FontMap(Arc<FontMapCatalog>);
impl fmt::Debug for FontMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontMap").field("faces", &self.0.faces.len()).field("installed", &self.0.installed.is_some()).finish()
    }
}

impl FontMap {
    pub fn new(faces: Vec<FontFace>) -> Self { Self(Arc::new(FontMapCatalog::new(faces, None))) }
    pub(crate) fn with_installed(faces: Vec<FontFace>, inst: &'static SystemFontIndex) -> Self {
        Self(Arc::new(FontMapCatalog::new(faces, Some(inst))))
    }
    pub(crate) fn identity(&self) -> usize { Arc::as_ptr(&self.0) as usize }
    pub fn faces(&self) -> &[FontFace] { &self.0.faces }
    pub fn same_map(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
    pub fn glyph_fallback(&self) -> Option<TextFontFallback> {
        self.0.installed.map(|_| crate::system_fonts::installed_fallback())
    }
    fn find_chooser_font(&self, req: &TextFontDescriptionValue) -> Result<Option<usize>, ToolkitError> {
        let Some(fam) = req.description.family.as_deref() else { return Ok(None); };
        for &i in self.0.family(fam) {
            let mut cand = self.faces()[i].desc_val()?;
            cand.merge(req, false);
            if cand.description.same_font(&req.description) { return Ok(Some(i)); }
        }
        Ok(None)
    }
    pub fn resolve(&self, desc: &TextFontDescription) -> Result<FontFace, ToolkitError> {
        Self::validate_map_description(desc)?;
        if let Some(f) = self.resolve_listed(desc) { return Ok(f); }
        let inst = self.0.installed.ok_or_else(err_no_font)?;
        if let Some(f) = inst.resolve(desc) { return Ok(f); }
        self.resolve_listed(&TextFontDescription { family: Some(DEFAULT_SANS_FAMILY.into()), ..desc.clone() }).ok_or_else(err_no_font)
    }
    fn resolve_listed(&self, desc: &TextFontDescription) -> Option<FontFace> {
        let best = |it: &mut dyn Iterator<Item = usize>| it.min_by_key(|&i| (self.faces()[i].style_distance(desc), i)).map(|i| self.faces()[i].clone());
        match desc.family.as_deref() {
            None => best(&mut (0..self.faces().len())),
            Some(fams) => fams.split(',').find_map(|f| best(&mut self.0.family(f).iter().copied())),
        }
    }
    pub(crate) fn validate_map_description(desc: &TextFontDescription) -> Result<(), ToolkitError> {
        if desc.family.as_ref().is_some_and(|n| valid_text(n).is_err()) || !(0..=MAX_WEIGHT).contains(&desc.weight) {
            return Err(err_desc());
        }
        Ok(())
    }
    fn face_rank(&self, desc: &TextFontDescription, i: usize) -> (Option<usize>, u32) {
        let face = &self.faces()[i];
        let pref = match desc.family.as_deref() {
            None => Some(0),
            Some(fams) => fams.split(',').position(|f| face.family.name.eq_ignore_ascii_case(trim_fam(f))),
        };
        (pref, face.style_distance(desc))
    }
    pub(crate) fn ranked_face_indices(&self, desc: &TextFontDescription) -> Result<Vec<usize>, ToolkitError> {
        Self::validate_map_description(desc)?;
        if self.faces().is_empty() { return Err(err_no_font()); }
        if let Some(inst) = self.0.installed {
            let mut ranked = Vec::new();
            for name in desc.family.as_deref().unwrap_or_default().split(',').chain(std::iter::once(DEFAULT_SANS_FAMILY)) {
                let mut idxs = self.0.family(name).to_vec();
                if idxs.is_empty() {
                    if let Some(f) = inst.generic_family(trim_fam(name)) { idxs = self.0.family(&f).to_vec(); }
                }
                idxs.retain(|i| !ranked.contains(i));
                idxs.sort_by_key(|&i| (self.face_rank(desc, i).1, i));
                ranked.extend(idxs);
            }
            return if ranked.is_empty() { Err(err_no_font()) } else { Ok(ranked) };
        }
        let mut idxs: Vec<usize> = (0..self.faces().len()).collect();
        idxs.sort_unstable_by_key(|&i| { let (p, d) = self.face_rank(desc, i); (p.unwrap_or(usize::MAX), d, i) });
        Ok(idxs)
    }
}

pub(crate) struct FontMapTextProvider { pub(crate) map: FontMap, pub(crate) base: TextFontDescription }
impl TextAttributeFontProvider for FontMapTextProvider {
    fn font(&self, desc: Option<&TextFontDescription>, _: Option<&str>, _: bool) -> Result<Arc<Font>, ToolkitError> {
        let mut w = desc.cloned().unwrap_or_else(|| self.base.clone());
        if w.family.is_none() { w.family = self.base.family.clone(); }
        self.map.resolve(&w)
            .or_else(|_| { w.family = self.base.family.clone(); self.map.resolve(&w) })
            .map(|f| f.font())
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text attribute: provider: {:?}", e.to_string())))
    }
    fn glyph_fallback(&self) -> Option<TextFontFallback> { self.map.glyph_fallback() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontChooserLevel(u32);
impl FontChooserLevel {
    pub const STYLE: Self = Self(1);
    pub const SIZE: Self = Self(2);
    pub const FEATURES: Self = Self(8);
    pub const DEFAULT: Self = Self(Self::STYLE.0 | Self::SIZE.0);
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
}

#[derive(Clone, Copy, Debug)]
pub struct FontPreviewPolicy { pub script: [u8; 4], pub direction: TextShapeDirection, pub dpi: f64 }
impl Default for FontPreviewPolicy {
    fn default() -> Self { Self { script: *b"Latn", direction: TextShapeDirection::LeftToRight, dpi: 96.0 } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontChooserProperty { Font, FontDescription, FontFeatures, Language, Level, PreviewText, ShowPreviewEntry, TweakAction }

#[derive(Clone)]
pub enum FontChooserValue {
    Text(String), Description(TextFontDescription), OptionalText(Option<String>),
    DescriptionValue(Option<TextFontDescriptionValue>), Level(FontChooserLevel),
    Boolean(bool), TweakAction(FontChooserTweakAction),
}

pub type FontFilter = Rc<dyn Fn(&FontFamily, &FontFace) -> bool>;

struct ChooserState {
    custom_map: Option<FontMap>, description: TextFontDescriptionValue,
    font_iter: Option<usize>, selected: Option<usize>, visible: Vec<usize>,
    listed: Option<(FontMap, FontChooserLevel, Vec<usize>)>,
    language: Option<String>, level: FontChooserLevel, show_preview_entry: bool,
    features: String, features_for: Option<(usize, bool, Option<String>)>, has_tweak: bool,
}

enum FeatureCtrl { Check(CheckButton), Radio(RadioButton) }
struct FeatureSample { font: Arc<Font>, text: String, features: Vec<TextShapeFeature> }
struct FeatureItem {
    tag: [u8; 4], control: FeatureCtrl, row: WidgetBox, example: DrawingArea,
    sample: RefCell<Option<FeatureSample>>, press: RefCell<Option<EventController>>,
}
struct FeatureGroup { body: WidgetBox, radio: bool, items: Vec<FeatureItem> }

#[doc(hidden)]
pub struct FontChooserInner {
    body: WidgetBox, stack: Stack, search: SearchEntry, list: TreeView, list_stack: Stack,
    preview_entry: Entry, preview_buffer: EditableBuffer, preview: DrawingArea,
    size: Scale, size_spin: SpinButton, font_name: Label, tweak_entry: Entry,
    tweak_preview: DrawingArea, size_label: Label, tweak_size: Scale, tweak_spin: SpinButton,
    feature_groups: Vec<FeatureGroup>, tweak_action: WidgetActionGroup,
    default_map: FontMap, policy: FontPreviewPolicy,
    state: RefCell<ChooserState>, filter: RefCell<Option<FontFilter>>,
    syncing: Cell<bool>, rebuild_pending: Cell<bool>,
    property: Signal<FontChooserProperty>, catalog_changed: Signal<()>,
    activated: Signal<String>, cancel_requested: Signal<()>,
}
impl Drop for FontChooserInner {
    fn drop(&mut self) {
        let _ = self.tweak_action.set_enabled(TWEAK_ACTION, false);
        for g in &self.feature_groups { for i in &g.items { if let Some(c) = i.press.take() { let _ = c.detach(); } } }
    }
}

#[derive(Clone)]
pub struct FontChooser(Rc<FontChooserInner>);
crate::impl_rc_handle!(FontChooser => FontChooserInner);
pub type WeakFontChooser = crate::handle::WeakHandle<FontChooser>;

#[derive(Clone)]
pub struct FontChooserTweakAction { owner: WeakFontChooser, group: WidgetActionGroup }
impl FontChooserTweakAction {
    pub const fn name(&self) -> &'static str { TWEAK_ACTION }
    pub fn state(&self) -> bool {
        self.group.action_info(TWEAK_ACTION).and_then(|i| i.state).and_then(|s| s.value().downcast_ref::<bool>().copied()).unwrap_or(false)
    }
    pub fn enabled(&self) -> bool {
        self.owner.upgrade().is_some_and(|c| !c.widget().is_destroyed()) && self.group.enabled(TWEAK_ACTION)
    }
    pub fn activate(&self) -> Result<bool, ToolkitError> {
        if !self.enabled() { return Ok(false); }
        self.group.activate(TWEAK_ACTION, None).map_err(body_err)
    }
    pub fn change_state(&self, value: bool) -> Result<bool, ToolkitError> {
        let Some(c) = self.owner.upgrade().filter(|_| self.enabled()) else { return Ok(false); };
        c.set_tweak_page(value)?; Ok(true)
    }
    pub fn connect_changed(&self, cb: impl Fn(bool, bool) + 'static) -> HandlerId {
        let (owner, group) = (self.owner.clone(), self.group.downgrade());
        self.group.connect_changed(move |n| {
            if n == TWEAK_ACTION { if let Some(g) = group.upgrade() { let a = Self { owner: owner.clone(), group: g }; cb(a.state(), a.enabled()); } }
        })
    }
    pub fn disconnect(&self, h: HandlerId) -> bool { self.group.disconnect(h) }
}

impl WidgetObject for FontChooser {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

struct FeaturePress(WeakCheckButton);
impl EventControllerClass for FeaturePress {
    fn handle_event(&self, _: &EventController, e: &GdkEvent) -> Result<bool, ToolkitError> {
        let ok = e.get_event_type() == GdkEventType::ButtonPress && e.get_button() == Some(GDK_BUTTON_SECONDARY);
        let Some(c) = self.0.upgrade().filter(|_| ok) else { return Ok(false); };
        c.set_inconsistent(true).map_err(|_| ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event"))?;
        Ok(true)
    }
}

fn size_controls(slider: &Adjustment, spin: &Adjustment) -> Result<(Scale, SpinButton), ToolkitError> {
    let sc = Scale::new(BoxOrientation::Horizontal, Some(slider.clone())).map_err(body_err)?;
    sc.set_draw_value(false).map_err(body_err)?;
    for &sz in SLIDER_SIZES { sc.add_mark(f64::from(sz), ScalePosition::Bottom, None).map_err(body_err)?; }
    sc.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(body_err)?;
    Ok((sc, SpinButton::new(Some(spin.clone()), 0.0, 0).map_err(body_err)?))
}

fn build_feature_groups() -> Result<Vec<FeatureGroup>, ToolkitError> {
    let mut groups = Vec::new();
    for &(title_s, radio, tags) in FEATURE_GROUPS {
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        let title = Label::new("");
        title.set_markup(format!("<b>{title_s}</b>"))?;
        title.set_xalign(0.0);
        let tw = title.widget();
        tw.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
        tw.set_margin_top(10); tw.set_margin_bottom(10); tw.set_visible(true)?;
        body.add(OwnedWidget::new(title)).map_err(body_err)?;
        let (mut items, mut first_radio) = (Vec::new(), None::<RadioButton>);
        for &name in tags {
            let lbl = feature_display_name(name);
            let control = if radio {
                let r = match &first_radio {
                    Some(f) => RadioButton::new_from(lbl, f).map_err(body_err)?,
                    None => RadioButton::new(lbl),
                };
                first_radio.get_or_insert_with(|| r.clone());
                FeatureCtrl::Radio(r)
            } else {
                let c = CheckButton::new(lbl); c.set_inconsistent(true)?;
                FeatureCtrl::Check(c)
            };
            let example = DrawingArea::new();
            let row = WidgetBox::new(BoxOrientation::Horizontal, 10);
            row.set_homogeneous(true).map_err(body_err)?;
            let (cw, cb) = match &control {
                FeatureCtrl::Check(c) => (c.widget(), OwnedWidget::new(c.clone())),
                FeatureCtrl::Radio(r) => (r.widget(), OwnedWidget::new(r.clone())),
            };
            row.add(cb).map_err(body_err)?;
            row.add(OwnedWidget::new(example.clone())).map_err(body_err)?;
            cw.set_visible(true)?; example.widget().set_visible(true)?;
            body.add(OwnedWidget::new(row.clone())).map_err(body_err)?;
            let mut tag = [b' '; 4]; tag.copy_from_slice(name.as_bytes());
            items.push(FeatureItem { tag, control, row, example, sample: RefCell::new(None), press: RefCell::new(None) });
        }
        if let Some(FeatureCtrl::Radio(r)) = items.first().map(|i| &i.control) { r.set_active(true).map_err(body_err)?; }
        groups.push(FeatureGroup { body, radio, items });
    }
    Ok(groups)
}

impl FontChooser {
    pub fn new(map: FontMap) -> Result<Self, ToolkitError> { Self::with_policy(map, FontPreviewPolicy::default()) }

    pub fn with_policy(map: FontMap, policy: FontPreviewPolicy) -> Result<Self, ToolkitError> {
        if !policy.dpi.is_finite() || policy.dpi <= 0.0 || !policy.script.iter().all(u8::is_ascii_alphabetic) {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "font chooser: invalid language"));
        }
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.widget().set_constructed_type("GtkFontChooserWidget", "fontchooser");
        let origin = std::time::Instant::now();
        let search = SearchEntry::new(move || u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX)).map_err(body_err)?;
        search.entry().set_placeholder_text(Some("Search font name")).map_err(body_err)?;
        search.entry().set_activates_default(true);
        search.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(body_err)?;
        let list = TreeView::new().map_err(body_err)?;
        let ren = CellRendererText::new();
        ren.renderer().set_padding(20, 10).map_err(body_err)?;
        let col = TreeViewColumn::new_with_attributes("", &ren.renderer(), &[("text", 0), ("font", 1)]).map_err(body_err)?;
        col.set_sizing(TreeColumnSizing::Fixed).map_err(body_err)?;
        list.append_column(&col).map_err(body_err)?;
        list.set_fixed_height_mode(true).map_err(body_err)?;
        list.set_headers_visible(false).map_err(body_err)?;
        list.set_enable_search(false);
        let policies = ScrolledWindowPolicies { horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic };
        let scroller = ScrolledWindow::new().map_err(body_err)?;
        scroller.set_shadow_type(FrameShadowType::In).map_err(body_err)?;
        scroller.widget().set_size_request(400, 300);
        scroller.set_policies(policies).map_err(body_err)?;
        scroller.set_child(Some(OwnedWidget::new(list.clone()))).map_err(body_err)?;
        let empty = Grid::new();
        let empty_icon = Image::new();
        empty_icon.set_from_icon_name(Some("edit-find-symbolic"), IconSize::BUTTON).map_err(body_err)?;
        empty_icon.set_pixel_size(72).map_err(body_err)?;
        let empty_lbl = Label::new("");
        empty_lbl.set_markup("<b><big>No Fonts Found</big></b>")?;
        for (r, obj) in [OwnedWidget::new(empty_icon), OwnedWidget::new(empty_lbl)].into_iter().enumerate() {
            let w = obj.widget_state();
            w.get_style_context().map_err(body_err)?.add_class("dim-label").map_err(body_err)?;
            w.set_visible(true)?;
            empty.attach_object(obj, GridAttachment::new(0, r as i32, 1, 1).map_err(body_err)?).map_err(body_err)?;
        }
        for ax in [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical] { empty.widget().set_alignment(ax, WidgetAlignment::Center); }
        let list_stack = Stack::new();
        list_stack.add_named(OwnedWidget::new(scroller.clone()), "list".into()).map_err(body_err)?;
        list_stack.add_named(OwnedWidget::new(empty.clone()), "empty".into()).map_err(body_err)?;
        list_stack.widget().set_expand(WidgetLayoutAxis::Vertical, true).map_err(body_err)?;
        let preview_buffer = EditableBuffer::new(DEF_PREVIEW).map_err(body_err)?;
        let preview_entry = Entry::new_with_buffer(&preview_buffer).map_err(body_err)?;
        preview_entry.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(body_err)?;
        let preview = DrawingArea::new();
        let slider_adj = Adjustment::new(DEF_SIZE, f64::from(SLIDER_SIZES[0]), f64::from(*SLIDER_SIZES.last().unwrap()), 1.0, 10.0, 0.0).map_err(body_err)?;
        let spin_adj = Adjustment::new(DEF_SIZE, MIN_SIZE, MAX_SIZE, 1.0, 10.0, 0.0).map_err(body_err)?;
        let (size, size_spin) = size_controls(&slider_adj, &spin_adj)?;
        let grid = Grid::new();
        grid.set_row_spacing(6); grid.set_column_spacing(6);
        for (obj, l, t, w) in [
            (OwnedWidget::new(search.clone()), 0, 0, 2), (OwnedWidget::new(list_stack.clone()), 0, 1, 2),
            (OwnedWidget::new(preview_entry.clone()), 0, 2, 2), (OwnedWidget::new(preview.clone()), 0, 3, 2),
            (OwnedWidget::new(size.clone()), 0, 4, 1), (OwnedWidget::new(size_spin.clone()), 1, 4, 1),
        ] {
            obj.widget_state().set_visible(true)?;
            grid.attach_object(obj, GridAttachment::new(l, t, w, 1).map_err(body_err)?).map_err(body_err)?;
        }
        let font_name = Label::new(""); font_name.set_xalign(0.0);
        let tweak_entry = Entry::new(DEF_PREVIEW).map_err(body_err)?;
        let tweak_preview = DrawingArea::new();
        let size_label = Label::new("Size");
        let (tweak_size, tweak_spin) = size_controls(&slider_adj, &spin_adj)?;
        let size_row = WidgetBox::new(BoxOrientation::Horizontal, 12);
        for obj in [OwnedWidget::new(size_label.clone()), OwnedWidget::new(tweak_size.clone()), OwnedWidget::new(tweak_spin.clone())] {
            obj.widget_state().set_visible(true)?;
            size_row.add(obj).map_err(body_err)?;
        }
        let feature_groups = build_feature_groups()?;
        let feature_box = WidgetBox::new(BoxOrientation::Vertical, 0);
        for g in &feature_groups { feature_box.add(OwnedWidget::new(g.body.clone())).map_err(body_err)?; }
        let tweaks = WidgetBox::new(BoxOrientation::Vertical, 12);
        let tw = tweaks.widget();
        tw.set_margin_start(12); tw.set_margin_end(12); tw.set_margin_top(12); tw.set_margin_bottom(12);
        for obj in [
            OwnedWidget::new(font_name.clone()), OwnedWidget::new(tweak_entry.clone()),
            OwnedWidget::new(tweak_preview.clone()), OwnedWidget::new(size_row.clone()), OwnedWidget::new(feature_box.clone()),
        ] {
            obj.widget_state().set_visible(true)?;
            tweaks.add(obj).map_err(body_err)?;
        }
        let tweak_scroller = ScrolledWindow::new().map_err(body_err)?;
        tweak_scroller.set_policies(policies).map_err(body_err)?;
        tweak_scroller.set_child(Some(OwnedWidget::new(tweaks.clone()))).map_err(body_err)?;
        let stack = Stack::new();
        stack.add_named(OwnedWidget::new(grid.clone()), "list".into()).map_err(body_err)?;
        stack.add_named(OwnedWidget::new(tweak_scroller.clone()), "tweaks".into()).map_err(body_err)?;
        body.pack_start(OwnedWidget::new(stack.clone()), true, true, 0).map_err(body_err)?;
        for w in [list.widget(), scroller.widget(), empty.widget(), list_stack.widget(), grid.widget(), size_row.widget(), feature_box.widget(), tweaks.widget(), tweak_scroller.widget(), stack.widget()] {
            w.set_visible(true)?;
        }
        let named = TextFontDescriptionValue::from_string(DEF_CHOOSER_FONT)?;
        let mut desc = match map.faces().first() {
            Some(_) if map.find_chooser_font(&named)?.is_some() => named,
            Some(f) => f.desc_val()?,
            None => named,
        };
        desc.merge(&TextFontDescriptionValue::new(
            TextFontDescription { size: (DEF_SIZE * f64::from(TEXT_FONT_SCALE)) as i32, ..Default::default() },
            &[TextAttributeKey::Size],
        )?, true);
        let font_iter = map.find_chooser_font(&desc)?;
        let ch = Self(Rc::new(FontChooserInner {
            body, stack, search, list, list_stack, preview_entry, preview_buffer, preview,
            size, size_spin, font_name, tweak_entry, tweak_preview, size_label, tweak_size, tweak_spin,
            feature_groups, tweak_action: WidgetActionGroup::new(), default_map: map, policy,
            state: RefCell::new(ChooserState {
                custom_map: None, description: desc, font_iter, selected: None, visible: Vec::new(),
                listed: None, language: Some("und".into()), level: FontChooserLevel::DEFAULT,
                show_preview_entry: true, features: String::new(), features_for: None, has_tweak: false,
            }),
            filter: RefCell::new(None), syncing: Cell::new(false), rebuild_pending: Cell::new(false),
            property: Signal::new(), catalog_changed: Signal::new(), activated: Signal::new(), cancel_requested: Signal::new(),
        }));
        ch.connect_template(&slider_adj, &spin_adj)?;
        ch.connect_features()?;
        ch.rebuild()?;
        Ok(ch)
    }

    fn connect_template(&self, slider: &Adjustment, spin: &Adjustment) -> Result<(), ToolkitError> {
        let stale = || ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "action: stale operation");
        let w = self.downgrade();
        self.0.tweak_action.add_action_with_state(TWEAK_ACTION, false, WidgetActionParameter::None, Some(WidgetActionState::new(false)), Rc::new(move |_| {
            let ch = w.upgrade().ok_or_else(stale)?;
            let st = ch.get_tweak_action().state();
            ch.set_tweak_page(!st).map_err(|_| stale())
        })).map_err(body_err)?;
        self.widget().insert_action_group("font", Some(self.0.tweak_action.clone())).map_err(body_err)?;
        let (w1, w2) = (self.downgrade(), self.downgrade());
        self.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) {
                if let Some(c) = w1.upgrade() { c.0.property.disconnect_all(); c.0.activated.disconnect_all(); let _ = c.0.tweak_action.set_enabled(TWEAK_ACTION, false); }
            }
        })?;
        self.widget().connect_mapping_changed(move |ch| {
            if ch.current { if let Some(c) = w2.upgrade() { let _ = c.map_reset(); } }
        })?;
        for to_tweak in [true, false] {
            let src = if to_tweak { &self.0.preview_entry } else { &self.0.tweak_entry };
            let w = self.downgrade();
            src.editable().connect_text_changed(move |ch| {
                let Some(c) = w.upgrade() else { return; };
                let dst = if to_tweak { &c.0.tweak_entry } else { &c.0.preview_entry };
                let _ = if dst.editable().text() == ch.text { c.preview_changed() } else { dst.set_text(&ch.text).map_err(body_err) };
            });
        }
        for adj in [slider, spin] {
            let w = self.downgrade();
            adj.connect_value_changed(move |ch| {
                if let Some(c) = w.upgrade().filter(|c| !c.0.syncing.get()) { let _ = c.size_changed(ch.value); }
            });
        }
        let (w3, w4, w5, w6) = (self.downgrade(), self.downgrade(), self.downgrade(), self.downgrade());
        self.0.search.connect_search_changed(move |_| { if let Some(c) = w3.upgrade() { let _ = c.rebuild(); } });
        self.0.search.connect_stop_search(move |_| {
            if let Some(c) = w4.upgrade() {
                if c.0.search.entry().editable().text().is_empty() { c.0.cancel_requested.emit(&()); }
                else { let _ = c.0.search.entry().set_text(""); }
            }
        });
        self.0.list.get_selection().connect_changed(move |ch| {
            if let Some(c) = w5.upgrade().filter(|c| !c.0.syncing.get()) {
                if let Some(row) = ch.selected.first().and_then(|p| p.indices().first()).and_then(|r| usize::try_from(*r).ok()) {
                    if let Some(idx) = c.0.state.borrow().visible.get(row).copied() {
                        if let Ok(v) = c.effective_map().faces()[idx].desc_val() { let _ = c.apply_description(v, false, true); }
                    }
                }
            }
        });
        self.0.list.connect_row_activated(move |_| { if let Some(c) = w6.upgrade() { let _ = c.activate_font(); } });
        for area in [&self.0.preview, &self.0.tweak_preview] {
            let w = self.downgrade();
            area.connect_draw(move |_, canvas| {
                let Some(c) = w.upgrade() else { return Ok(DrawingAreaDrawControl::Continue); };
                let fills = c.preview_fills().map_err(|_| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, "drawing area: callback rejected: 1"))?;
                for f in fills { canvas.fill_path(f.path, f.color, f.rule)?; }
                Ok(DrawingAreaDrawControl::Handled)
            });
        }
        Ok(())
    }

    fn connect_features(&self) -> Result<(), ToolkitError> {
        for (gi, g) in self.0.feature_groups.iter().enumerate() {
            for (ii, item) in g.items.iter().enumerate() {
                let w = self.downgrade();
                let on_change = move || { if let Some(c) = w.upgrade() { let _ = c.features_changed(); } };
                match &item.control {
                    FeatureCtrl::Radio(r) => { r.connect_toggled(move |_| on_change())?; }
                    FeatureCtrl::Check(ck) => {
                        let oc2 = on_change.clone();
                        ck.connect_toggled(move |_| oc2())?;
                        ck.connect_presentation_changed(move |_| on_change())?;
                        let wc = ck.downgrade();
                        ck.connect_clicked(move |_| {
                            if let Some(ck) = wc.upgrade() { if ck.presentation().inconsistent { let _ = ck.set_inconsistent(false).and_then(|()| ck.set_active(true)); } }
                        })?;
                        item.press.replace(Some(EventController::with_class(&ck.widget(), Rc::new(FeaturePress(ck.downgrade()))).map_err(body_err)?));
                    }
                }
                let w = self.downgrade();
                item.example.connect_draw(move |_, canvas| {
                    let Some(c) = w.upgrade() else { return Ok(DrawingAreaDrawControl::Continue); };
                    let fills = c.example_fills(gi, ii).map_err(|_| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, "drawing area: callback rejected: 1"))?;
                    for f in fills { canvas.fill_path(f.path, f.color, f.rule)?; }
                    Ok(DrawingAreaDrawControl::Handled)
                });
            }
        }
        Ok(())
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakFontChooser { crate::handle::RcHandle::downgrade(self) }
    pub fn search_entry(&self) -> SearchEntry { self.0.search.clone() }
    fn get_tweak_action(&self) -> FontChooserTweakAction { FontChooserTweakAction { owner: self.downgrade(), group: self.0.tweak_action.clone() } }
    fn live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }
    fn notify(&self, props: &[FontChooserProperty]) { for p in props { self.0.property.emit(p); } }
    fn effective_map(&self) -> FontMap { self.0.state.borrow().custom_map.clone().unwrap_or_else(|| self.0.default_map.clone()) }
    fn selected_face(&self) -> Option<FontFace> { self.0.state.borrow().selected.and_then(|i| self.effective_map().faces().get(i).cloned()) }
    fn retained_face(&self) -> Option<FontFace> { self.0.state.borrow().font_iter.and_then(|i| self.effective_map().faces().get(i).cloned()) }

    fn set_tweak_page(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let (page, entry) = if v { ("tweaks", &self.0.tweak_entry) } else { ("list", self.0.search.entry()) };
        self.0.stack.set_visible_child_name(page).map_err(body_err)?;
        entry.grab_focus_without_selecting().map_err(body_err)?;
        self.0.tweak_action.set_state(TWEAK_ACTION, WidgetActionState::new(v)).map_err(body_err)
    }
    fn map_reset(&self) -> Result<(), ToolkitError> {
        self.0.search.entry().set_text("").map_err(body_err)?;
        self.0.stack.set_visible_child_name("list").map_err(body_err)?;
        self.0.tweak_action.set_state(TWEAK_ACTION, WidgetActionState::new(false)).map_err(body_err)
    }
    fn size_changed(&self, v: f64) -> Result<(), ToolkitError> {
        let d = TextFontDescriptionValue::new(TextFontDescription {
            size: (v * f64::from(TEXT_FONT_SCALE)).round() as i32,
            absolute_size: self.font_desc().absolute_size, ..Default::default()
        }, &[TextAttributeKey::Size])?;
        self.set_font_description_value(Some(&d))
    }

    pub fn font_map(&self) -> Option<FontMap> { self.0.state.borrow().custom_map.clone() }
    pub fn set_font_map(&self, map: Option<FontMap>) -> Result<(), ToolkitError> {
        self.live()?;
        if match (&self.0.state.borrow().custom_map, &map) { (None, None) => true, (Some(a), Some(b)) => a.same_map(b), _ => false } { return Ok(()); }
        let eff = map.as_ref().unwrap_or(&self.0.default_map);
        let fi = eff.find_chooser_font(&self.0.state.borrow().description.clone())?;
        let retired = {
            let mut st = self.0.state.borrow_mut();
            st.selected = None; st.font_iter = fi; st.visible.clear();
            std::mem::replace(&mut st.custom_map, map)
        };
        drop(retired);
        self.rebuild()
    }
    pub fn set_filter_func(&self, filter: Option<FontFilter>) -> Result<(), ToolkitError> {
        self.live()?;
        drop(self.0.filter.replace(filter));
        self.0.state.borrow_mut().listed = None;
        self.rebuild()
    }
    pub fn font_family(&self) -> Option<FontFamily> { self.retained_face().map(|f| f.family) }
    pub fn font_size(&self) -> i32 { if self.selected_face().is_some() { self.font_desc().size } else { -1 } }
    pub fn font_desc(&self) -> TextFontDescription { self.0.state.borrow().description.description.clone() }
    fn get_font_desc(&self) -> Option<TextFontDescriptionValue> { let st = self.0.state.borrow(); st.selected.map(|_| st.description.clone()) }
    pub fn get_font(&self) -> Option<String> { self.get_font_desc().map(|v| v.to_description_string()) }
    pub fn font(&self) -> String { self.0.state.borrow().description.to_description_string() }
    pub fn language(&self) -> String { self.get_language().unwrap_or_default() }
    pub fn get_language(&self) -> Option<String> { self.0.state.borrow().language.clone() }
    pub fn set_language(&self, lang: &str) -> Result<(), ToolkitError> { self.set_language_val(Some(lang)) }
    pub fn level(&self) -> FontChooserLevel { self.0.state.borrow().level }
    pub fn font_features(&self) -> String { self.0.state.borrow().features.clone() }

    pub fn set_font_description_value(&self, desc: Option<&TextFontDescriptionValue>) -> Result<(), ToolkitError> {
        let d = match desc {
            Some(v) => TextFontDescriptionValue::new(v.description.clone(), &v.fields().collect::<Vec<_>>())?,
            None => TextFontDescriptionValue::from_string(DEF_CHOOSER_FONT)?,
        };
        self.apply_description(d, false, false)
    }

    fn apply_description(&self, req: TextFontDescriptionValue, replace: bool, clear_var: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let (mut merged, prev_iter) = {
            let st = self.0.state.borrow();
            if !clear_var && st.description.description.same_font(&req.description) { return Ok(()); }
            (st.description.clone(), st.font_iter)
        };
        let fi = if replace || FACE_FIELDS.iter().any(|f| req.is_set(*f)) { self.effective_map().find_chooser_font(&req)? } else { prev_iter };
        if replace { merged = req; } else {
            if clear_var { merged.unset_fields(&[TextAttributeKey::FontVariations])?; }
            merged.merge(&req, true);
            if req.is_set(TextAttributeKey::Size) {
                merged.description.size = merged.description.size.clamp(TEXT_FONT_SCALE, (MAX_SIZE as i32) * TEXT_FONT_SCALE);
            }
            if req.is_set(TextAttributeKey::FontVariations) && merged.description.variations.as_deref() == Some("") {
                merged.unset_fields(&[TextAttributeKey::Variant])?;
            }
        }
        {
            let mut st = self.0.state.borrow_mut();
            st.description = merged; st.font_iter = fi;
            st.selected = fi.filter(|i| st.visible.contains(i));
        }
        self.rebuild()?;
        self.notify(&[FontChooserProperty::FontDescription, FontChooserProperty::Font]);
        Ok(())
    }

    pub fn set_font(&self, font: &str) -> Result<(), ToolkitError> {
        valid_text(font)?;
        let d = TextFontDescriptionValue::from_string(font)?;
        self.live()?;
        if self.0.state.borrow().description.description.same_font(&d.description) {
            self.notify(&[FontChooserProperty::Font]); return Ok(());
        }
        self.set_font_description_value(Some(&d))
    }

    fn preview_changed(&self) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.preview.queue_draw(); self.0.tweak_preview.queue_draw();
        self.notify(&[FontChooserProperty::PreviewText]);
        Ok(())
    }
    fn set_language_val(&self, lang: Option<&str>) -> Result<(), ToolkitError> {
        self.live()?;
        let lang = lang.map(canonical_language).transpose().map_err(|_| ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "font chooser: invalid language"))?;
        if self.get_language() == lang { return Ok(()); }
        self.0.state.borrow_mut().language = lang;
        self.notify(&[FontChooserProperty::Language]);
        self.live()?;
        self.0.preview.queue_draw(); self.0.tweak_preview.queue_draw();
        Ok(())
    }
    fn set_level(&self, level: FontChooserLevel) -> Result<(), ToolkitError> {
        if self.level() == level { return Ok(()); }
        self.live()?;
        self.0.state.borrow_mut().level = level;
        self.rebuild()?;
        self.notify(&[FontChooserProperty::Level, FontChooserProperty::FontDescription, FontChooserProperty::Font]);
        Ok(())
    }

    fn features_changed(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let mut feats = String::new();
        for item in self.0.feature_groups.iter().flat_map(|g| g.items.iter()).rev() {
            let val = match &item.control {
                FeatureCtrl::Radio(r) => (r.is_active() && &item.tag != b"xxxx").then_some(1),
                FeatureCtrl::Check(c) => { let s = c.snapshot(); (!s.presentation.inconsistent).then_some(u8::from(s.active)) }
            };
            if let Some(v) = val {
                if !feats.is_empty() { feats.push_str(", "); }
                feats.push_str(&format!("\"{}\" {v}", String::from_utf8_lossy(&item.tag)));
            }
        }
        let changed = { let mut st = self.0.state.borrow_mut(); let ch = st.features != feats; st.features = feats; ch };
        if changed { self.notify(&[FontChooserProperty::FontFeatures]); }
        self.update_preview_attrs()
    }

    fn update_preview_attrs(&self) -> Result<(), ToolkitError> {
        let (desc, feats) = { let st = self.0.state.borrow(); (st.description.clone(), st.features.clone()) };
        let mut style = TextTagStyle::default();
        style.set_property("font-desc", TextTagValue::FontDescription(Some(desc)))?;
        style.set_property("font-features", TextTagValue::Text(Some(feats)))?;
        let attrs = LabelAttributes::new(&[LabelAttribute { start_byte: 0, end_byte: usize::MAX, style }]);
        for e in [&self.0.preview_entry, &self.0.tweak_entry] { e.set_attributes(Some(&attrs)).map_err(body_err)?; }
        self.0.preview.queue_draw(); self.0.tweak_preview.queue_draw();
        Ok(())
    }

    pub fn property(&self, p: FontChooserProperty) -> FontChooserValue {
        match p {
            FontChooserProperty::Font => FontChooserValue::OptionalText(self.get_font()),
            FontChooserProperty::FontDescription => FontChooserValue::DescriptionValue(self.get_font_desc()),
            FontChooserProperty::FontFeatures => FontChooserValue::Text(self.font_features()),
            FontChooserProperty::Language => FontChooserValue::OptionalText(self.get_language()),
            FontChooserProperty::Level => FontChooserValue::Level(self.level()),
            FontChooserProperty::PreviewText => FontChooserValue::Text(self.0.preview_buffer.text()),
            FontChooserProperty::ShowPreviewEntry => FontChooserValue::Boolean(self.0.state.borrow().show_preview_entry),
            FontChooserProperty::TweakAction => FontChooserValue::TweakAction(self.get_tweak_action()),
        }
    }
    pub fn set_property(&self, p: FontChooserProperty, v: FontChooserValue) -> Result<(), ToolkitError> {
        use FontChooserProperty as P;
        use FontChooserValue as V;
        match (p, v) {
            (P::TweakAction, _) => Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::PermissionDenied, "font chooser: read only")),
            (P::Font, V::Text(s)) => self.set_font(&s),
            (P::Font, V::OptionalText(s)) => self.set_font(s.as_deref().unwrap_or(DEF_CHOOSER_FONT)),
            (P::FontDescription, V::Description(d)) => self.set_font_description_value(Some(&TextFontDescriptionValue::from_description(d)?)),
            (P::FontDescription, V::DescriptionValue(d)) => self.set_font_description_value(d.as_ref()),
            (P::Language, V::Text(s)) => self.set_language(&s),
            (P::Language, V::OptionalText(s)) => self.set_language_val(s.as_deref()),
            (P::Level, V::Level(l)) => self.set_level(l),
            (P::PreviewText, V::Text(t)) => {
                valid_text(&t)?; self.live()?;
                if self.0.preview_buffer.text() == t { self.notify(&[P::PreviewText]); Ok(()) }
                else { self.0.preview_entry.set_text(&t).map_err(body_err) }
            }
            (P::ShowPreviewEntry, V::Boolean(show)) => {
                self.live()?;
                if self.0.state.borrow().show_preview_entry == show { return Ok(()); }
                self.0.state.borrow_mut().show_preview_entry = show;
                self.0.preview_entry.widget().set_visible(show)?;
                self.notify(&[P::ShowPreviewEntry]);
                Ok(())
            }
            _ => Err(err_unsup()),
        }
    }

    fn activate_font(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if self.selected_face().is_none() { return Err(err_no_font()); }
        let f = self.font(); valid_text(&f)?;
        self.0.activated.emit(&f);
        Ok(())
    }

    fn rebuild(&self) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.rebuild_pending.set(true);
        if self.0.syncing.replace(true) { return Ok(()); }
        let mut res = Ok(());
        while res.is_ok() && self.0.rebuild_pending.replace(false) { res = self.rebuild_once(); }
        self.0.syncing.set(false);
        res
    }

    fn row_title(face: &FontFace, level: FontChooserLevel) -> String {
        if level.contains(FontChooserLevel::STYLE) { format!("{} {}", face.family.name, face.name) } else { face.family.name.clone() }
    }

    fn rebuild_once(&self) -> Result<(), ToolkitError> {
        let map = self.effective_map();
        self.0.list.widget().set_font_map(Some(&map)).map_err(body_err)?;
        let (level, desc) = (self.level(), self.font_desc());
        let filter = self.0.filter.borrow().clone();
        let search = self.0.search.entry().editable().text().to_lowercase();
        let (mut visible, mut fams) = (Vec::new(), HashSet::new());
        for (i, face) in map.faces().iter().enumerate() {
            if !filter.as_ref().is_none_or(|f| f(&face.family, face)) { continue; }
            if !level.contains(FontChooserLevel::STYLE) && !fams.insert(face.family.name.as_str()) { continue; }
            let title = Self::row_title(face, level).to_lowercase();
            if search.split(' ').all(|t| title.contains(t)) { visible.push(i); }
        }
        let unchanged = self.0.state.borrow().listed.as_ref().is_some_and(|(m, l, r)| m.same_map(&map) && *l == level && *r == visible);
        if !unchanged {
            let model = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).map_err(body_err)?;
            for &i in &visible {
                let face = &map.faces()[i];
                model.insert_with_values(-1, &[
                    (0, ColumnValue::String(Some(Self::row_title(face, level)))),
                    (1, ColumnValue::String(Some(face.desc_val()?.to_description_string()))),
                ]).map_err(body_err)?;
            }
            self.0.list.set_model(Some(model.model())).map_err(body_err)?;
            self.0.state.borrow_mut().listed = Some((map.clone(), level, visible.clone()));
        }
        let selected = self.0.state.borrow().font_iter.filter(|i| visible.contains(i));
        match selected.and_then(|i| visible.iter().position(|&r| r == i)) {
            Some(r) => self.0.list.set_cursor(&TreePath::from_indices(&[r as i32]).map_err(body_err)?, None, false).map_err(body_err)?,
            None => self.0.list.get_selection().unselect_all().map_err(body_err)?,
        }
        self.0.list_stack.set_visible_child_name(if visible.is_empty() { "empty" } else { "list" }).map_err(body_err)?;
        let sel_changed = {
            let mut st = self.0.state.borrow_mut();
            let ch = st.selected != selected;
            st.visible = visible; st.selected = selected; ch
        };
        let show_sz = level.contains(FontChooserLevel::SIZE);
        for w in [self.0.size.widget(), self.0.size_spin.widget(), self.0.size_label.widget().clone(), self.0.tweak_size.widget(), self.0.tweak_spin.widget()] {
            w.set_visible(show_sz)?;
        }
        let retained = self.retained_face();
        let has_tweak = self.update_feature_page(retained.as_ref())?;
        self.0.tweak_action.set_enabled(TWEAK_ACTION, has_tweak).map_err(body_err)?;
        self.0.font_name.set_text(retained.as_ref().map(|f| Self::row_title(f, level)).unwrap_or_default())?;
        let pts = f64::from(desc.size) / f64::from(TEXT_FONT_SCALE);
        self.0.size_spin.adjustment().set_value(pts).map_err(body_err)?;
        self.0.size.adjustment().set_value(pts.clamp(f64::from(SLIDER_SIZES[0]), f64::from(*SLIDER_SIZES.last().unwrap()))).map_err(body_err)?;
        if let Some(f) = &retained {
            let h = self.line_height(&f.font(), pts, desc.absolute_size);
            for a in [&self.0.preview, &self.0.tweak_preview] { a.widget().set_size_request(-1, h); }
        }
        self.update_preview_attrs()?;
        self.0.catalog_changed.emit(&());
        if sel_changed { self.notify(&[FontChooserProperty::Font, FontChooserProperty::FontDescription]); }
        Ok(())
    }

    fn update_feature_page(&self, face: Option<&FontFace>) -> Result<bool, ToolkitError> {
        let (feats, lang, font) = (self.level().contains(FontChooserLevel::FEATURES), self.get_language(), face.map(FontFace::font));
        let key = font.as_ref().map(|f| (Arc::as_ptr(f) as usize, feats, lang.clone()));
        { let st = self.0.state.borrow(); if st.features_for.is_some() && st.features_for == key { return Ok(st.has_tweak); } }
        for g in &self.0.feature_groups {
            g.body.widget().set_visible(false)?;
            for i in &g.items { i.row.widget().set_visible(false)?; }
        }
        let mut has_tweak = false;
        if let (true, Some(face)) = (feats, face) {
            let font = face.font();
            let info = font_layout_info(&font, lang.as_deref());
            for g in &self.0.feature_groups {
                for item in &g.items {
                    if !info.tags.contains(&item.tag) { continue; }
                    has_tweak = true;
                    self.show_feature_item(item, &font, &info)?;
                    g.body.widget().set_visible(true)?;
                    if let (true, Some(def)) = (g.radio, g.items.first()) {
                        self.show_feature_item(def, &font, &info)?;
                        if let FeatureCtrl::Radio(r) = &def.control { r.set_active(true).map_err(body_err)?; }
                    }
                }
            }
        }
        let mut st = self.0.state.borrow_mut();
        st.features_for = key; st.has_tweak = has_tweak;
        Ok(has_tweak)
    }

    fn show_feature_item(&self, item: &FeatureItem, font: &Arc<Font>, info: &FontLayoutInfo) -> Result<(), ToolkitError> {
        let name = std::str::from_utf8(&item.tag).unwrap_or_default();
        let lbl = info.names.iter().find(|(t, _)| *t == item.tag).map(|(_, l)| l.clone()).unwrap_or_else(|| feature_display_name(name));
        match &item.control { FeatureCtrl::Check(c) => c.set_label(lbl)?, FeatureCtrl::Radio(r) => r.set_label(lbl)? }
        let sample = feature_sample(item.tag, info).map(|(text, features)| FeatureSample { font: font.clone(), text, features });
        let req = match &sample {
            Some(s) => {
                let run = self.shape_line(s.font.clone(), &s.text, DEF_SIZE, false, s.features.clone())?;
                ((run.advance()[0].abs() + 2.0 * PREVIEW_MARGIN).ceil() as i32, self.line_height(&s.font, DEF_SIZE, false))
            }
            None => (0, 0),
        };
        item.sample.replace(sample);
        item.example.widget().set_size_request(req.0, req.1);
        item.example.queue_draw();
        item.row.widget().set_visible(true)?;
        Ok(())
    }

    fn example_fills(&self, gi: usize, ii: usize) -> Result<Vec<VectorFill>, ToolkitError> {
        let Some(item) = self.0.feature_groups.get(gi).and_then(|g| g.items.get(ii)) else { return Ok(Vec::new()); };
        let sample = item.sample.borrow();
        let Some(s) = sample.as_ref() else { return Ok(Vec::new()); };
        let run = self.shape_line(s.font.clone(), &s.text, DEF_SIZE, false, s.features.clone())?;
        run.vector_fills(FlattenOptions::default(), ProfiledColor::new([0.0; 3], 1.0, RgbProfile::Srgb).map_err(body_err)?).map_err(body_err)
    }

    fn font_px(&self, pts: f64, abs: bool) -> f64 { if abs { pts } else { pts * self.0.policy.dpi / 72.0 } }
    fn line_height(&self, font: &Font, pts: f64, abs: bool) -> i32 {
        let m = font.metrics();
        let px = (f64::from(m.ascent) - f64::from(m.descent)) * self.font_px(pts, abs) / f64::from(font.units_per_em());
        (px + 2.0 * PREVIEW_MARGIN).ceil() as i32
    }
    fn shape_line(&self, font: Arc<Font>, text: &str, pts: f64, abs: bool, features: Vec<TextShapeFeature>) -> Result<ShapedTextRun, ToolkitError> {
        let sz = self.font_px(pts.max(MIN_SIZE), abs);
        let bl = PathPoint::new(PREVIEW_MARGIN, PREVIEW_MARGIN + f64::from(font.metrics().ascent) * sz / f64::from(font.units_per_em())).map_err(body_err)?;
        let mut opts = ShapedTextRunOptions::new(bl, sz, self.0.policy.direction);
        opts.missing_glyphs = MissingGlyphPolicy::Notdef;
        let mut cfg = TextShapingConfig::new(self.0.policy.script);
        cfg.language = self.get_language();
        cfg.features = features;
        ShapedTextRun::from_text(font, text, opts, &cfg).map_err(body_err)
    }
    fn preview_fills(&self) -> Result<Vec<VectorFill>, ToolkitError> {
        self.live()?;
        let Some(face) = self.selected_face() else { return Ok(Vec::new()); };
        let desc = self.font_desc();
        let mut cfg = TextShapingConfig::new(self.0.policy.script);
        if let Some(f) = &desc.features { append_font_features(&mut cfg, f); }
        append_font_features(&mut cfg, &self.font_features());
        let text = self.0.preview_buffer.text();
        let run = self.shape_line(face.font(), &text, f64::from(desc.size) / f64::from(TEXT_FONT_SCALE), desc.absolute_size, cfg.features)?;
        run.vector_fills(FlattenOptions::default(), ProfiledColor::new([0.0; 3], 1.0, RgbProfile::Srgb).map_err(body_err)?).map_err(body_err)
    }

    crate::signal_methods! {
        pub connect connect_property_changed(&FontChooserProperty) => [0.property];
        pub disconnect disconnect_property_changed => [0.property];
        pub connect connect_font_activated(&String) => [0.activated];
    }
}

const LETTER_CASE_TAGS: &[&str] = &["smcp", "c2sc", "pcap", "c2pc", "unic", "cpsp", "case"];
const NUM_CASE_TAGS: &[&str] = &["xxxx", "lnum", "onum"];
const NUM_SPACE_TAGS: &[&str] = &["xxxx", "pnum", "tnum"];
const CHAR_VAR_TAGS: &[&str] = &[
    "swsh", "cswh", "calt", "falt", "hist", "salt", "jalt", "titl", "rand",
    "ss01", "ss02", "ss03", "ss04", "ss05", "ss06", "ss07", "ss08", "ss09", "ss10",
    "ss11", "ss12", "ss13", "ss14", "ss15", "ss16", "ss17", "ss18", "ss19", "ss20",
];
const FEATURE_GROUPS: &[(&str, bool, &[&str])] = &[
    ("Ligatures", false, &["liga", "dlig", "hlig", "clig"]),
    ("Letter Case", false, LETTER_CASE_TAGS),
    ("Number Case", true, NUM_CASE_TAGS),
    ("Number Spacing", true, NUM_SPACE_TAGS),
    ("Number Formatting", false, &["zero", "nalt", "frac"]),
    ("Character Variants", false, CHAR_VAR_TAGS),
];
const FEATURE_NAMES: &[(&str, &str)] = &[
    ("liga", "Standard Ligatures"), ("dlig", "Discretionary Ligatures"), ("hlig", "Historical Ligatures"),
    ("clig", "Contextual Ligatures"), ("smcp", "Small Capitals"), ("c2sc", "Small Capitals From Capitals"),
    ("pcap", "Petite Capitals"), ("c2pc", "Petite Capitals From Capitals"), ("unic", "Unicase"),
    ("cpsp", "Capital Spacing"), ("case", "Case-Sensitive Forms"), ("lnum", "Lining Figures"),
    ("onum", "Oldstyle Figures"), ("pnum", "Proportional Figures"), ("tnum", "Tabular Figures"),
    ("zero", "Slashed Zero"), ("nalt", "Alternate Annotation Forms"), ("frac", "Fractions"),
    ("swsh", "Swash"), ("cswh", "Contextual Swash"), ("calt", "Contextual Alternates"),
    ("falt", "Final Glyph on Line Alternates"), ("hist", "Historical Forms"), ("salt", "Stylistic Alternates"),
    ("jalt", "Justification Alternates"), ("titl", "Titling"), ("rand", "Randomize"),
];

fn feature_display_name(tag: &str) -> String {
    if tag == "xxxx" { return "Default".into(); }
    if let Some(n) = tag.strip_prefix("ss").and_then(|s| s.parse::<u32>().ok()) { return format!("Stylistic Set {n}"); }
    FEATURE_NAMES.iter().find(|(k, _)| *k == tag).map_or_else(|| tag.to_owned(), |(_, v)| (*v).to_owned())
}

fn feature_sample(tag: [u8; 4], info: &FontLayoutInfo) -> Option<(String, Vec<TextShapeFeature>)> {
    let name = std::str::from_utf8(&tag).ok()?;
    if NUM_CASE_TAGS.contains(&name) || NUM_SPACE_TAGS.contains(&name) {
        return Some(("0123456789".into(), vec![TextShapeFeature { tag, value: 1, bytes: None }]));
    }
    let input = match name {
        "case" => "A-B[Cq]".into(),
        "zero" => "0".into(),
        "frac" => "1/2 2/3 7/8".into(),
        n if LETTER_CASE_TAGS.contains(&n) => "AaBbCc…".into(),
        n if n == "nalt" || CHAR_VAR_TAGS.contains(&n) => info.affected.iter().find(|(t, _)| *t == tag).map(|(_, s)| s.clone())?,
        _ => return None,
    };
    if input.is_empty() { return None; }
    let text = format!("{input} ⟶ {input}");
    Some((text.clone(), vec![
        TextShapeFeature { tag, value: 0, bytes: Some(0..input.len()) },
        TextShapeFeature { tag, value: 1, bytes: Some(text.len() - input.len()..text.len()) },
    ]))
}

#[derive(Default)]
struct FontLayoutInfo { tags: Vec<[u8; 4]>, names: Vec<([u8; 4], String)>, affected: Vec<([u8; 4], String)> }

fn layout_features(
    scripts: &read_fonts::tables::layout::ScriptList<'_>,
    features: &read_fonts::tables::layout::FeatureList<'_>,
    script: [u8; 4],
    lang: Option<[u8; 4]>,
) -> Vec<([u8; 4], u16)> {
    let recs = scripts.script_records();
    let find = |t: [u8; 4]| recs.iter().find(|r| r.script_tag().to_be_bytes() == t);
    let Some(rec) = find(script).or_else(|| [*b"DFLT", *b"dflt", *b"latn"].into_iter().find_map(find)) else { return Vec::new(); };
    let Ok(tbl) = rec.script(scripts.offset_data()) else { return Vec::new(); };
    let sys = lang.and_then(|l| tbl.lang_sys_records().iter().find(|s| s.lang_sys_tag().to_be_bytes() == l))
        .map(|s| s.lang_sys(tbl.offset_data())).or_else(|| tbl.default_lang_sys());
    let Some(Ok(sys)) = sys else { return Vec::new(); };
    sys.feature_indices().iter().filter_map(|i| {
        let idx = i.get();
        features.feature_records().get(usize::from(idx)).map(|r| (r.feature_tag().to_be_bytes(), idx))
    }).collect()
}

fn font_layout_info(font: &Font, language: Option<&str>) -> FontLayoutInfo {
    use read_fonts::tables::gsub::{SingleSubst, SubstitutionSubtables as Sub};
    use read_fonts::tables::layout::FeatureParams;
    use read_fonts::TableProvider;
    let bytes = font.source_bytes();
    let Ok(src) = read_fonts::FontRef::new(&bytes) else { return FontLayoutInfo::default(); };
    let (gsub, gpos) = (src.gsub().ok(), src.gpos().ok());
    let gl = gsub.as_ref().and_then(|t| Some((t.script_list().ok()?, t.feature_list().ok()?)));
    let pl = gpos.as_ref().and_then(|t| Some((t.script_list().ok()?, t.feature_list().ok()?)));
    let mut ls = (*b"DFLT", None);
    if let Some(prim) = language.and_then(|l| l.split(['-', '_']).next()).filter(|p| !p.is_empty() && *p != "und") {
        'outer: for (sl, _) in gl.iter().chain(pl.iter()) {
            for rec in sl.script_records() {
                if let Ok(sc) = rec.script(sl.offset_data()) {
                    for sys in sc.lang_sys_records() {
                        let t = sys.lang_sys_tag().to_be_bytes();
                        if String::from_utf8_lossy(&t).trim_end().eq_ignore_ascii_case(prim) { ls = (rec.script_tag().to_be_bytes(), Some(t)); break 'outer; }
                    }
                }
            }
        }
    }
    let gf = gl.as_ref().map(|(s, f)| layout_features(s, f, ls.0, ls.1)).unwrap_or_default();
    let pf = pl.as_ref().map(|(s, f)| layout_features(s, f, ls.0, ls.1)).unwrap_or_default();
    let mut info = FontLayoutInfo { tags: gf.iter().chain(&pf).map(|(t, _)| *t).collect(), ..Default::default() };
    let (Some(gsub), Some((_, fl))) = (gsub.as_ref(), gl.as_ref()) else { return info; };
    for (tag, idx) in &gf {
        let Some(rec) = fl.feature_records().get(usize::from(*idx)) else { continue; };
        let Ok(feat) = rec.feature(fl.offset_data()) else { continue; };
        if let Some(Ok(FeatureParams::StylisticSet(p))) = feat.feature_params() {
            if let Ok(recs) = font.name_records() {
                let en = FontNameLanguage::Platform(0x0409);
                if let Some(name) = recs.iter()
                    .filter(|r| r.name_id == p.ui_name_id().to_u16() && r.text.as_ref().is_some_and(|t| !t.is_empty()))
                    .min_by_key(|r| !(r.platform == 3 && r.language == en)).and_then(|r| r.text.clone())
                { info.names.push((*tag, name)); }
            }
        }
        let name = String::from_utf8_lossy(tag);
        let limit = if name == "nalt" { Some(3) } else if CHAR_VAR_TAGS.contains(&name.as_ref()) { Some(10) } else { None };
        if let Some(limit) = limit {
            if !info.affected.iter().any(|(t, _)| t == tag) {
                let mut glyphs = BTreeSet::new();
                if let Ok(lookups) = gsub.lookup_list() {
                    for li in feat.lookup_list_indices() {
                        if let Ok(sub) = lookups.lookups().get(usize::from(li.get())).and_then(|l| l.subtables()) {
                            let mut add = |cov: Result<read_fonts::tables::layout::CoverageTable<'_>, read_fonts::ReadError>| {
                                if let Ok(c) = cov { glyphs.extend(c.iter().map(|g| g.to_u16())); }
                            };
                            match sub {
                                Sub::Single(l) => l.iter().flatten().for_each(|t| add(match &t { SingleSubst::Format1(f) => f.coverage(), SingleSubst::Format2(f) => f.coverage() })),
                                Sub::Multiple(l) => l.iter().flatten().for_each(|t| add(t.coverage())),
                                Sub::Alternate(l) => l.iter().flatten().for_each(|t| add(t.coverage())),
                                Sub::Ligature(l) => l.iter().flatten().for_each(|t| add(t.coverage())),
                                Sub::Reverse(l) => l.iter().flatten().for_each(|t| add(t.coverage())),
                                _ => {}
                            }
                        }
                    }
                }
                let (mut txt, mut cnt) = (String::new(), 0);
                for sc in 0..=0xFFFFu32 {
                    if let Some(ch) = char::from_u32(sc) {
                        if let Ok(Some(g)) = font.glyph_for_char(ch) {
                            if glyphs.contains(&g.value()) {
                                txt.push(ch); cnt += 1;
                                if cnt == limit { txt.push('…'); break; }
                            }
                        }
                    }
                }
                info.affected.push((*tag, txt));
            }
        }
    }
    info
}

#[derive(Clone)]
pub struct FontChooserWidget(FontChooser);
impl FontChooserWidget { pub fn new(map: FontMap) -> Result<Self, ToolkitError> { Ok(Self(FontChooser::new(map)?)) } }
impl Deref for FontChooserWidget { type Target = FontChooser; fn deref(&self) -> &FontChooser { &self.0 } }
impl WidgetObject for FontChooserWidget {
    fn widget_state(&self) -> WidgetState { self.0.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.forall_children() }
}

#[derive(Clone)]
pub struct FontChooserDialog { dialog: DialogWindow, chooser: FontChooser, cancel: Button }
impl FontChooserDialog {
    pub fn new(title: Option<&str>, parent: Option<&Window>, map: FontMap) -> Result<Self, ToolkitError> {
        let d = Self::with_chooser(title, FontChooser::new(map)?)?;
        d.window().set_transient_for(parent).map_err(body_err)?;
        Ok(d)
    }
    pub fn with_settings(title: Option<&str>, parent: Option<&Window>, map: FontMap, s: &Settings) -> Result<Self, ToolkitError> {
        let c = FontChooser::new(map)?;
        c.widget().set_settings(Some(s.clone()))?;
        let d = Self::with_chooser(title, c)?;
        d.window().set_transient_for(parent).map_err(body_err)?;
        Ok(d)
    }
    pub fn with_chooser(title: Option<&str>, chooser: FontChooser) -> Result<Self, ToolkitError> {
        let settings = chooser.widget().bound_settings()?;
        let dialog = DialogWindow::with_preferences(title, None, None, settings.as_ref()).map_err(body_err)?;
        dialog.window().widget().set_constructed_type("GtkFontChooserDialog", "window");
        let cancel = dialog.add_button("_Cancel", ResponseId::CANCEL).map_err(body_err)?;
        dialog.add_button("_Select", ResponseId::OK).map_err(body_err)?;
        dialog.get_content_area().pack_start(OwnedWidget::new(chooser.clone()), true, true, 0).map_err(body_err)?;
        chooser.widget().set_visible(true)?;
        dialog.set_default_response(ResponseId::OK).map_err(body_err)?;
        let (wc, wd) = (cancel.downgrade(), dialog.downgrade());
        chooser.0.cancel_requested.connect(move |_| { if let Some(b) = wc.upgrade() { let _ = b.activate(); } });
        chooser.connect_font_activated(move |_| { if let Some(d) = wd.upgrade() { let _ = d.response(ResponseId::OK); } });
        Ok(Self { dialog, chooser, cancel })
    }
    pub fn window(&self) -> Window { self.dialog.window() }
    pub fn dialog(&self) -> DialogWindow { self.dialog.clone() }
    pub fn cancel_button(&self) -> Button { self.cancel.clone() }
}
impl Deref for FontChooserDialog { type Target = FontChooser; fn deref(&self) -> &FontChooser { &self.chooser } }
impl WidgetObject for FontChooserDialog {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().forall_children() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontButtonProperty { FontName, ShowSize, ShowStyle, Title, UseFont, UseSize }
const BUTTON_NOTIFY: &[&str] = &["font-name", "show-size", "show-style", "title", "use-font", "use-size"];
impl FontButtonProperty {
    fn notify_name(self) -> &'static str {
        match self { Self::FontName => "font-name", Self::ShowSize => "show-size", Self::ShowStyle => "show-style", Self::Title => "title", Self::UseFont => "use-font", Self::UseSize => "use-size" }
    }
    fn from_notify(n: &str) -> Option<Self> {
        Some(match n { "font-name" => Self::FontName, "show-size" => Self::ShowSize, "show-style" => Self::ShowStyle, "title" => Self::Title, "use-font" => Self::UseFont, "use-size" => Self::UseSize, _ => return None })
    }
}

#[derive(Clone, Debug)]
pub enum FontButtonValue { Text(Option<String>), Boolean(bool) }

fn font_button_css(val: &TextFontDescriptionValue, use_size: bool) -> String {
    let d = &val.description;
    let mut css = String::from("* { ");
    if let Some(fam) = d.family.as_ref().filter(|_| val.is_set(TextAttributeKey::Family)) {
        css.push_str("font-family: ");
        for (i, f) in fam.split(',').enumerate() {
            if i != 0 { css.push(','); }
            css.push('"');
            for ch in f.trim_matches(|c: char| c.is_ascii_whitespace()).chars() {
                match ch { '"' | '\\' => { css.push('\\'); css.push(ch); } c if c.is_control() => css.push_str(&format!("\\{:x} ", c as u32)), c => css.push(c) }
            }
            css.push('"');
        }
        css.push_str("; ");
    }
    let style = match d.style { TextFontStyle::Normal => Some("normal"), TextFontStyle::Oblique => Some("oblique"), TextFontStyle::Italic => Some("italic"), _ => None };
    let variant = match d.variant { TextFontVariant::Normal => Some("normal"), TextFontVariant::SmallCaps => Some("small-caps"), _ => None };
    let weight = CSS_WEIGHTS.iter().find(|(w, _)| *w == d.weight).map(|(_, w)| w.to_string());
    let stretch = match d.stretch {
        TextFontStretch::UltraCondensed => Some("ultra-condensed"), TextFontStretch::ExtraCondensed => Some("extra-condensed"),
        TextFontStretch::Condensed => Some("condensed"), TextFontStretch::SemiCondensed => Some("semi-condensed"),
        TextFontStretch::Normal => Some("normal"), TextFontStretch::SemiExpanded => Some("semi-expanded"),
        TextFontStretch::Expanded => Some("expanded"), TextFontStretch::ExtraExpanded => Some("extra-expanded"),
        TextFontStretch::UltraExpanded => Some("ultra-expanded"), _ => None,
    };
    for (k, n, r) in [
        (TextAttributeKey::Style, "font-style", style.map(str::to_owned)),
        (TextAttributeKey::Variant, "font-variant", variant.map(str::to_owned)),
        (TextAttributeKey::Weight, "font-weight", weight),
        (TextAttributeKey::Stretch, "font-stretch", stretch.map(str::to_owned)),
    ] {
        if let Some(r) = r.filter(|_| val.is_set(k)) { css.push_str(&format!("{n}: {r}; ")); }
    }
    if use_size && val.is_set(TextAttributeKey::Size) { css.push_str(&format!("font-size: {}pt; ", d.size / TEXT_FONT_SCALE)); }
    css.push('}');
    css
}

fn font_size_caption(v: f64) -> String {
    let text = if v == 0.0 || !v.is_finite() { format!("{v}") } else {
        let exp = v.abs().log10().floor() as i32;
        let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s };
        if !(-4..4).contains(&exp) {
            let f = format!("{v:.3e}");
            let (m, p) = f.split_once('e').unwrap_or((&f, "0"));
            let p: i32 = p.parse().unwrap_or(0);
            format!("{}e{}{:02}", trim(m.to_owned()), if p < 0 { '-' } else { '+' }, p.abs())
        } else { trim(format!("{v:.*}", (3 - exp).max(0) as usize)) }
    };
    format!("{text:>2}")
}

#[doc(hidden)]
pub struct FontButtonInner {
    body: WidgetBox, button: Button, font_label: Label, size_label: Label,
    font_provider: RefCell<Option<CssProvider>>, chooser: FontChooser,
    title: RefCell<Option<String>>, show_size: Cell<bool>, show_style: Cell<bool>,
    use_font: Cell<bool>, use_size: Cell<bool>, dialog: RefCell<Option<FontChooserDialog>>,
    font_set: Signal<FontButton>, accepting: Cell<bool>,
}

#[derive(Clone)]
pub struct FontButton(Rc<FontButtonInner>);
crate::impl_rc_handle!(FontButton => FontButtonInner);
pub type WeakFontButton = crate::handle::WeakHandle<FontButton>;

impl WidgetObject for FontButton {
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        let src = self.button();
        let h = src.connect_clicked(move |_| cb()).map_err(ToolkitError::from)?;
        Ok(Some(WidgetActivationConnection::new(self.widget(), move || { src.disconnect_clicked(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl FontButton {
    pub fn new(map: FontMap) -> Result<Self, ToolkitError> {
        let chooser = FontChooser::new(map)?;
        chooser.apply_description(TextFontDescriptionValue::from_string(DEF_BUTTON_FONT)?, true, false)?;
        let body = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let button = Button::new("");
        button.widget().set_constructed_type("GtkFontButton", "button");
        let cap = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let (font_label, size_label) = (Label::new(""), Label::new(""));
        cap.add(OwnedWidget::new(font_label.clone())).map_err(body_err)?;
        cap.add(OwnedWidget::new(size_label.clone())).map_err(body_err)?;
        font_label.widget().set_no_show_all(true)?; size_label.widget().set_no_show_all(true)?;
        button.set_child(Some(&OwnedWidget::new(cap.clone())))?;
        body.add(OwnedWidget::new(button.clone())).map_err(body_err)?;
        button.widget().set_visible(true)?; cap.widget().set_visible(true)?; font_label.widget().set_visible(true)?;
        font_label.widget().set_font_map(Some(&chooser.effective_map()))?;
        font_label.widget().set_text_render_services(Some(Arc::new(LabelRenderServices::new(TextShapingConfig::new(chooser.0.policy.script)))))?;
        font_label.widget().get_style_context().map_err(body_err)?;
        let owner = Self(Rc::new(FontButtonInner {
            body, button, font_label, size_label, font_provider: RefCell::new(None), chooser,
            title: RefCell::new(Some("Pick a Font".into())), show_size: Cell::new(true), show_style: Cell::new(true),
            use_font: Cell::new(false), use_size: Cell::new(false), dialog: RefCell::new(None),
            font_set: Signal::new(), accepting: Cell::new(false),
        }));
        let (w1, w2, w3, w4) = (owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade());
        owner.0.button.connect_clicked(move |_| { if let Some(o) = w1.upgrade() { let _ = o.open_dialog(); } })?;
        owner.0.chooser.connect_property_changed(move |p| {
            if !matches!(p, FontChooserProperty::Font | FontChooserProperty::FontDescription) { return; }
            if let Some(o) = w2.upgrade() {
                if o.synchronize().is_ok() && *p == FontChooserProperty::Font && !o.0.accepting.get() {
                    let w = o.widget(); let _f = w.freeze_notify();
                    w.notify_property("font"); w.notify_property("font-desc");
                    w.notify_property(FontButtonProperty::FontName.notify_name());
                }
            }
        });
        owner.0.chooser.0.catalog_changed.connect(move |_| { if let Some(o) = w3.upgrade() { let _ = o.synchronize(); } });
        owner.widget().connect_changed(move |ch| {
            if matches!(ch, WidgetChange::Destroyed) {
                if let Some(o) = w4.upgrade() {
                    o.0.font_set.disconnect_all(); o.0.chooser.widget().destroy();
                    if let Some(d) = o.0.dialog.borrow().clone() { d.window().widget().destroy(); }
                }
            }
        })?;
        owner.synchronize()?;
        Ok(owner)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn chooser(&self) -> FontChooser { self.0.chooser.clone() }
    pub fn downgrade(&self) -> WeakFontButton { crate::handle::RcHandle::downgrade(self) }
    pub fn font_name(&self) -> String { self.0.chooser.font() }
    pub fn show_size(&self) -> bool { self.0.show_size.get() }
    pub fn title(&self) -> Option<String> { self.0.title.borrow().clone() }
    pub fn size_label(&self) -> Label { self.0.size_label.clone() }

    pub fn set_font_name(&self, font: &str) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?; valid_text(font)?;
        self.0.chooser.apply_description(TextFontDescriptionValue::from_string(font)?, true, false)?;
        if let Some(d) = self.0.dialog.borrow().clone().filter(|d| !d.window().widget().is_destroyed()) {
            d.chooser.set_font_description_value(Some(&self.0.chooser.0.state.borrow().description.clone()))?;
        }
        Ok(true)
    }
    pub fn set_title(&self, title: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if let Some(t) = title { valid_text(t)?; }
        drop(self.0.title.replace(title.map(str::to_owned)));
        if let Some(d) = self.0.dialog.borrow().clone() { d.window().set_title(title).map_err(body_err)?; }
        self.widget().notify_property(FontButtonProperty::Title.notify_name());
        Ok(())
    }
    fn set_flag(&self, p: FontButtonProperty, v: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let cell = match p {
            FontButtonProperty::ShowSize => &self.0.show_size, FontButtonProperty::ShowStyle => &self.0.show_style,
            FontButtonProperty::UseFont => &self.0.use_font, FontButtonProperty::UseSize => &self.0.use_size,
            _ => return Err(err_unsup()),
        };
        if cell.replace(v) == v { return Ok(()); }
        if matches!(p, FontButtonProperty::UseFont | FontButtonProperty::UseSize) { self.sync_provider()?; } else { self.synchronize()?; }
        self.widget().notify_property(p.notify_name());
        Ok(())
    }
    pub fn set_use_font(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag(FontButtonProperty::UseFont, v) }
    pub fn set_property(&self, p: FontButtonProperty, v: FontButtonValue) -> Result<(), ToolkitError> {
        let _f = self.widget().freeze_property_notify();
        match (p, v) {
            (FontButtonProperty::FontName, FontButtonValue::Text(Some(s))) => { self.set_font_name(&s)?; self.widget().notify_property("font-name"); Ok(()) }
            (FontButtonProperty::Title, FontButtonValue::Text(t)) => self.set_title(t.as_deref()),
            (p, FontButtonValue::Boolean(b)) => self.set_flag(p, b),
            _ => Err(err_unsup()),
        }
    }

    fn sync_provider(&self) -> Result<(), ToolkitError> {
        let desired = self.0.use_font.get().then(|| font_button_css(&self.0.chooser.0.state.borrow().description, self.0.use_size.get()));
        if desired.is_none() && self.0.font_provider.borrow().is_none() { return Ok(()); }
        let lbl = self.0.font_label.widget();
        let ctx = if lbl.is_destroyed() {
            lbl.retained_style_context().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))?
        } else { lbl.get_style_context().map_err(body_err)? };
        match desired {
            Some(rule) => {
                let existing = self.0.font_provider.borrow().clone();
                let prov = existing.unwrap_or_else(|| {
                    let p = CssProvider::new();
                    self.0.font_provider.replace(Some(p.clone()));
                    ctx.add_css_provider(&p, CSS_PRIORITY);
                    p
                });
                prov.load_from_data(&rule, CSS_PRIORITY).map_err(body_err)?;
            }
            None => { if let Some(p) = self.0.font_provider.take() { ctx.remove_css_provider(&p); } }
        }
        if !lbl.is_destroyed() { lbl.queue_resize().map_err(body_err)?; lbl.queue_draw().map_err(body_err)?; }
        Ok(())
    }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let face = self.0.chooser.selected_face();
        let fam = face.as_ref().map_or("None", |f| f.family.name());
        let cap = if self.0.show_style.get() { format!("{fam} {}", face.as_ref().map_or("", FontFace::name)) } else { fam.to_owned() };
        self.0.font_label.set_text(cap)?;
        self.0.font_label.widget().set_font_map(Some(&self.0.chooser.effective_map()))?;
        if self.show_size() {
            let d = self.0.chooser.font_desc();
            self.0.size_label.set_text(format!("{}{}", font_size_caption(f64::from(d.size) / f64::from(TEXT_FONT_SCALE)), if d.absolute_size { "px" } else { "" }))?;
        }
        self.0.size_label.widget().set_visible(self.show_size())?;
        self.sync_provider()
    }

    pub fn open_dialog(&self) -> Result<FontChooserDialog, ToolkitError> {
        self.widget().ensure_live()?;
        let existing = self.0.dialog.borrow().clone().filter(|d| !d.window().widget().is_destroyed());
        let dialog = match existing {
            Some(d) => d,
            None => {
                let ch = FontChooser::new(self.0.chooser.effective_map())?;
                ch.set_level(self.0.chooser.level())?;
                ch.set_language_val(self.0.chooser.get_language().as_deref())?;
                if let Some(s) = self.widget().bound_settings()? { ch.widget().set_settings(Some(s))?; }
                let d = FontChooserDialog::with_chooser(self.title().as_deref(), ch)?;
                if let Some(p) = self.widget().containing_window()? {
                    d.window().set_transient_for(Some(&p)).map_err(body_err)?;
                    d.window().inherit_modality(&p).map_err(body_err)?;
                }
                let (w, src) = (self.downgrade(), d.chooser.downgrade());
                d.dialog().connect_response(move |(dlg, r)| {
                    if let Some(o) = w.upgrade() {
                        let _ = dlg.window().widget().set_visible(false);
                        if *r == ResponseId::OK {
                            if let Some(v) = src.upgrade().and_then(|c| c.get_font_desc()) { let _ = o.accept_desc(&v); }
                        }
                    }
                });
                d.window().widget().connect_specific_event(WidgetEventKind::Delete, |_| true)?;
                drop(self.0.dialog.replace(Some(d.clone())));
                d
            }
        };
        if !dialog.window().widget().is_visible() {
            dialog.chooser.set_font_description_value(Some(&self.0.chooser.0.state.borrow().description.clone()))?;
        }
        dialog.window().widget().set_visible(true)?;
        Ok(dialog)
    }

    fn accept_desc(&self, desc: &TextFontDescriptionValue) -> Result<(), ToolkitError> {
        let d = TextFontDescriptionValue::new(desc.description.clone(), &desc.fields().collect::<Vec<_>>())?;
        self.widget().ensure_live()?;
        self.0.accepting.set(true);
        let res = self.0.chooser.apply_description(d, true, false);
        self.0.accepting.set(false);
        res?;
        self.synchronize()?;
        let w = self.widget();
        w.notify_property("font"); w.notify_property("font-desc"); w.notify_property("font-name");
        self.0.font_set.emit(self);
        Ok(())
    }

    crate::signal_methods! { pub connect connect_font_set(&FontButton) => [0.font_set]; }
    pub fn connect_property_changed(&self, cb: impl Fn(&FontButtonProperty) + 'static) -> HandlerId {
        self.widget().connect_notify_details(BUTTON_NOTIFY, move |ev| {
            if let Some(p) = FontButtonProperty::from_notify(ev.name) { cb(&p); }
        })
    }
    pub fn disconnect_property_changed(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }
}

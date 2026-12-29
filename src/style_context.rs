//! Module: hex_toolkit.style_context
//! Purpose: Bind CSS identity/providers to local widgets and style captures.
//! Created: 2026-10-05
//! Architecture: Weak widget lifetimes and retained acyclic style parents own CSS inputs;
//! invalidations run outside borrows and captures freeze nodes, provider scopes and values.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::css::{
    CssBackgroundImage, CssBorderImageSlice, CssBorderImageSource, CssBorderImageWidth,
    CssBorderStyle, CssBorderWidths, CssBoxShadows, CssCascade, CssColorScope, CssComputedStyle,
    CssCornerRadius, CssExtraStyle, CssFontInputs, CssFontProperties, CssIconImageReference,
    CssImageReference, CssImageServices, CssImageSource, CssImageUrl, CssInsets, CssNode,
    CssPropertyOverride, CssProvider, CssSiblingPosition, CssState, CssStyleChange, CssStyleInputs,
    CssStylesheet, WeakCssProvider, css_image_load_error, css_property_is_untyped,
    resolve_css_bindings_scoped, resolve_css_extras, resolve_css_font_properties,
    resolve_css_scoped_resuming,
};
use crate::css_animation::{CssKeyframeStyles, StyleAnimator};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_pacing::{GdkFrameClock, GdkFramePhase};
use crate::gdk_desktop::{GdkNativeScreen, GdkScreen};
use crate::handle::WeakHandle;
use crate::icon_theme::IconTheme;
use crate::identity::OwnerId;
use crate::image::ImageResourceNamespace;
use crate::settings::{SettingValue, Settings};
use crate::signal::{HandlerId, Signal};
use crate::style_values::{
    STYLE_FONT_POINTS_PER_INCH, StylePropertyRegistry, StylePropertySpec, StyleValue,
    parse_css_style_property,
};
use crate::surface::RgbaPixel;
use crate::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextFontDescription, TextFontDescriptionValue,
    TextFontGravity, TextFontStretch, TextFontStyle, TextFontVariant,
};
use crate::theme::{StyleEngine, ThemeColor, current_theme};
use crate::widget::{WeakWidgetState, WidgetChange, WidgetState};
use crate::widget_layout::Border;
use crate::widget_paint::{WidgetPaintPadding, WidgetPaintStyle};
use crate::widget_path::{WidgetPath, WidgetPathState};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

const DEFAULT_STYLE_SCALE: i32 = 1;
const CSS_ENGINE_PROPERTY: &str = "engine";
const CSS_ENGINE_NONE: &str = "none";
const BORDER_RADIUS_QUERY_PERCENT_BASE: f64 = 100.0;
const STYLE_COMPUTE_MEMO_ENTRIES: usize = 8;

/// GTK_STYLE_PROVIDER_PRIORITY_APPLICATION, the priority of application stylesheets.
pub const STYLE_PROVIDER_PRIORITY_APPLICATION: u32 = 600;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StyleProviderId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StyleScreenProviderId(OwnerId);

#[derive(Clone, Copy, Eq, PartialEq)]
enum ChangeKind {
    State,
    Transient,
    Always,
    Silent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StylePropertyValue {
    Font(Option<TextFontDescription>),
    BorderStyle(CssBorderStyle),
    BoxShadows(CssBoxShadows),
    Color(ProfiledColor),
    Number(f64),
    Length(f64),
    Insets(Border),
    BackgroundImage(Option<CssBackgroundImage>),
    BorderImage(Option<CssBorderImageSource>),
    CornerRadius(CssCornerRadius),
    KeyBindings(Vec<String>),
    FontFamilies(Vec<String>),
    FontStyle(TextFontStyle),
    FontVariant(TextFontVariant),
    FontWeight(i32),
    FontStretch(TextFontStretch),
    Engine(Option<String>),
}

fn source_mismatch() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "style context: source mismatch")
}

fn unsupported_property(property: &str) -> ToolkitError {
    ToolkitError::message(
        ErrorDomain::Style,
        ErrorKind::Unsupported,
        format!("style context: unsupported property: {:?}", property.to_owned()),
    )
}

struct CssSourceBinding {
    provider: CssProvider,
    handler: HandlerId,
    priority: u32,
    view: RefCell<(u64, Arc<CssStylesheet>)>,
}

impl CssSourceBinding {
    fn new(provider: &CssProvider, handler: HandlerId, priority: u32) -> Self {
        Self {
            provider: provider.clone(),
            handler,
            priority,
            view: RefCell::new((provider.revision(), Arc::new(provider.stylesheet().with_priority(priority)))),
        }
    }

    fn view(&self) -> Arc<CssStylesheet> {
        let rev = self.provider.revision();
        let mut cached = self.view.borrow_mut();
        if cached.0 != rev {
            *cached = (rev, Arc::new(self.provider.stylesheet().with_priority(self.priority)));
        }
        cached.1.clone()
    }
}

impl Drop for CssSourceBinding {
    fn drop(&mut self) { self.provider.disconnect_changed(self.handler); }
}

enum ProviderSource {
    Sheet(Arc<CssStylesheet>),
    Css(CssSourceBinding),
}

impl ProviderSource {
    fn sheet(&self) -> Arc<CssStylesheet> {
        match self {
            Self::Sheet(s) => s.clone(),
            Self::Css(b) => b.view(),
        }
    }

    fn css_source(&self) -> Option<&CssProvider> {
        match self {
            Self::Css(b) => Some(&b.provider),
            Self::Sheet(_) => None,
        }
    }
}

#[derive(Clone)]
struct SavedStyleNode {
    node: CssNode,
    flags: WidgetPathState,
}

struct State {
    node: CssNode,
    flags: WidgetPathState,
    scale: i32,
    path: Option<WidgetPath>,
    saved: Vec<SavedStyleNode>,
    parent: Option<StyleContext>,
    providers: Vec<ProviderSource>,
    destroyed: bool,
}

#[doc(hidden)]
pub struct Inner {
    id: OwnerId,
    widget: WeakWidgetState,
    state: RefCell<State>,
    changed: Signal<()>,
    widget_handler: Cell<Option<HandlerId>>,
    in_changed: Cell<bool>,
    initializing_sources: Cell<bool>,
    suppress_owner_redraw: Cell<bool>,
    services: RefCell<StyleContextServices>,
    computed_memo: RefCell<Vec<StyleComputeEntry>>,
    traversal_depth: Cell<u32>,
    traversal_cache: RefCell<Option<(u64, Rc<StylePath>)>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let (Some(w), Some(h)) = (self.widget.upgrade(), self.widget_handler.take()) {
            w.disconnect_changed(h);
        }
    }
}

#[derive(Clone)]
pub struct StyleContext {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(StyleContext => Inner, inner);

impl StyleContext {
    pub fn set_state(&self, value: CssState) {
        self.set_state_flags(WidgetPathState::from_css(value));
    }

    pub fn add_provider(&self, stylesheet: Arc<CssStylesheet>) -> StyleProviderId {
        self.push_provider(ProviderSource::Sheet(stylesheet))
    }

    pub fn theme_pixel(&self, token: &str) -> Result<Option<RgbaPixel>, ToolkitError> {
        let normalized = token.trim().replace('.', "_");
        let color = match self.lookup_color(&normalized)? {
            Some(c) => Some(c),
            None => current_theme().token_color(token).map(ThemeColor::profiled),
        };
        Ok(color.map(|c| c.convert(RgbProfile::Srgb).color.to_pixel()))
    }

    pub fn get_border_color(&self, state: WidgetPathState) -> Result<ProfiledColor, ToolkitError> {
        self.color_property("border-color", state)
    }

    pub fn get_background_color(&self, state: WidgetPathState) -> Result<ProfiledColor, ToolkitError> {
        self.color_property("background-color", state)
    }

    pub fn new(
        widget: &WidgetState,
        name: &str,
        id: Option<&str>,
        classes: &[&str],
        state: CssState,
    ) -> Result<Self, ToolkitError> {
        Self::construct(widget, CssNode::new(name, id, classes, state)?)
    }

    pub(crate) fn new_retained_widget(
        widget: &WidgetState,
        name: &str,
        id: Option<&str>,
        flags: WidgetPathState,
        registry: StylePropertyRegistry,
    ) -> Result<Self, ToolkitError> {
        let ctx = Self::construct(widget, CssNode::new(name, id, &[], flags.css_state())?)?;
        ctx.inner.services.borrow_mut().registry = registry;
        ctx.inner.state.borrow_mut().flags = flags;
        Ok(ctx)
    }

    fn construct(widget: &WidgetState, mut node: CssNode) -> Result<Self, ToolkitError> {
        let mut flags = WidgetPathState::from_css(node.state());
        if !flags.contains(WidgetPathState::DIR_LTR) && !flags.contains(WidgetPathState::DIR_RTL) {
            flags = flags.union(WidgetPathState::DIR_LTR);
        }
        node.set_state(flags.css_state());
        let ctx = Self {
            inner: Rc::new(Inner {
                id: OwnerId::new(),
                widget: widget.downgrade(),
                state: RefCell::new(State {
                    node,
                    flags,
                    scale: DEFAULT_STYLE_SCALE,
                    path: None,
                    saved: Vec::new(),
                    parent: None,
                    providers: Vec::new(),
                    destroyed: widget.is_destroyed(),
                }),
                changed: Signal::new(),
                widget_handler: Cell::new(None),
                in_changed: Cell::new(false),
                initializing_sources: Cell::new(true),
                suppress_owner_redraw: Cell::new(false),
                services: RefCell::new(StyleContextServices::default()),
                computed_memo: RefCell::new(Vec::new()),
                traversal_depth: Cell::new(0),
                traversal_cache: RefCell::new(None),
            }),
        };
        if !widget.is_destroyed() {
            widget.synchronize_style_sources(&ctx)?;
            let weak = ctx.downgrade();
            let handler = widget.connect_changed(move |change| {
                if !matches!(change, WidgetChange::Visible(_)) {
                    if let Some(c) = weak.upgrade() {
                        c.widget_changed(matches!(change, WidgetChange::Destroyed));
                    }
                }
            })?;
            ctx.inner.widget_handler.set(Some(handler));
        }
        ctx.inner.initializing_sources.set(false);
        Ok(ctx)
    }

    pub(crate) fn id(&self) -> OwnerId { self.inner.id }
    pub(crate) fn same_context(&self, other: &Self) -> bool { self.inner.id == other.inner.id }
    pub fn downgrade(&self) -> WeakHandle<StyleContext> { crate::handle::RcHandle::downgrade(self) }
    pub fn widget(&self) -> Option<WidgetState> { self.inner.widget.upgrade() }
    pub fn node(&self) -> CssNode { self.inner.state.borrow().node.clone() }
    pub(crate) fn set_suppress_owner_redraw(&self, suppress: bool) {
        self.inner.suppress_owner_redraw.set(suppress);
    }

    pub fn get_state(&self) -> WidgetPathState { self.inner.state.borrow().flags }
    pub fn get_scale(&self) -> i32 { self.inner.state.borrow().scale }
    pub fn get_parent(&self) -> Option<Self> { self.inner.state.borrow().parent.clone() }
    pub fn has_class(&self, class: &str) -> bool { self.inner.state.borrow().node.classes().iter().any(|v| v == class) }

    pub(crate) fn declared_root_node(&self) -> CssNode {
        let s = self.inner.state.borrow();
        s.saved.first().map_or(&s.node, |r| &r.node).clone()
    }

    pub fn set_state_flags(&self, flags: WidgetPathState) {
        if self.get_state() != flags {
            self.commit(ChangeKind::State, |s| {
                s.flags = flags;
                s.node.set_state(flags.css_state());
            });
        }
    }

    pub fn add_class(&self, class: &str) -> Result<(), ToolkitError> {
        let mut node = self.node();
        if node.add_class(class)? {
            self.commit(ChangeKind::Transient, |s| s.node = node);
        }
        Ok(())
    }

    pub fn remove_class(&self, class: &str) {
        let mut node = self.node();
        if node.remove_class(class) {
            self.commit(ChangeKind::Transient, |s| s.node = node);
        }
    }

    pub fn set_scale(&self, scale: i32) -> Result<(), ToolkitError> {
        if self.get_scale() != scale {
            self.commit(ChangeKind::Always, |s| s.scale = scale);
        }
        Ok(())
    }

    pub fn save(&self) {
        self.commit(ChangeKind::Silent, |s| {
            s.saved.push(SavedStyleNode { node: s.node.clone(), flags: s.flags });
        });
    }

    pub fn restore(&self) -> Result<(), ToolkitError> {
        if self.inner.state.borrow().saved.is_empty() {
            return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "style context: unpaired restore"));
        }
        self.commit(ChangeKind::Silent, |s| {
            if let Some(saved) = s.saved.pop() {
                s.node = saved.node;
                s.flags = saved.flags;
            }
        });
        Ok(())
    }

    pub(crate) fn set_widget_path(&self, path: &WidgetPath) -> Result<(), ToolkitError> {
        let path = path.copy();
        let node = match path.css_nodes()?.pop() {
            Some(node) => node,
            None => CssNode::new("widget", None, &[], CssState::default())?,
        };
        self.commit(ChangeKind::Always, |s| {
            let mut node = node;
            if let Some(root) = s.saved.first_mut() {
                node.set_state(root.flags.css_state());
                root.node = node;
            } else {
                node.set_state(s.flags.css_state());
                s.node = node;
            }
            s.path = Some(path);
        });
        Ok(())
    }

    pub(crate) fn set_identity(&self, name: &str, id: Option<&str>, classes: &[&str]) -> Result<(), ToolkitError> {
        let current = self.node();
        let node = CssNode::new(name, id, classes, current.state())?;
        if node != current {
            self.commit(ChangeKind::Transient, |s| s.node = node);
        }
        Ok(())
    }

    pub(crate) fn set_widget_id(&self, id: Option<&str>) -> Result<(), ToolkitError> {
        let (mut node, mut saved, path) = {
            let s = self.inner.state.borrow();
            let last = s.path.as_ref().and_then(|p| p.length().checked_sub(1)).map(|l| l as i32);
            let path_ok = match (&s.path, last) {
                (Some(p), Some(l)) => p.iter_get_name(l)?.as_deref() == id,
                _ => true,
            };
            if path_ok && s.node.id() == id && s.saved.first().is_none_or(|n| n.node.id() == id) {
                return Ok(());
            }
            (s.node.clone(), s.saved.clone(), s.path.as_ref().map(WidgetPath::copy))
        };
        node.set_id(id)?;
        if let Some(root) = saved.first_mut() {
            root.node.set_id(id)?;
        }
        if let Some(path) = &path {
            if let Some(last) = path.length().checked_sub(1) {
                path.iter_set_nullable_name(last as i32, id)?;
            }
        }
        self.commit(ChangeKind::Always, |s| {
            s.node = node;
            s.saved = saved;
            s.path = path;
        });
        Ok(())
    }

    pub(crate) fn set_parent(&self, parent: Option<&StyleContext>) -> Result<(), ToolkitError> {
        let mut current = parent.cloned();
        while let Some(ctx) = current {
            if ctx.same_context(self) {
                return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::Cycle, "style context: parent cycle"));
            }
            current = ctx.get_parent();
        }
        let unchanged = match (self.get_parent(), parent) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_context(b),
            _ => false,
        };
        if !unchanged {
            let mut retired = None;
            self.commit(ChangeKind::Always, |s| retired = std::mem::replace(&mut s.parent, parent.cloned()));
            drop(retired);
        }
        Ok(())
    }

    pub fn add_css_provider(&self, source: &CssProvider, priority: u32) -> StyleProviderId {
        self.remove_css_provider(source);
        let weak = self.downgrade();
        let handler = source.connect_changed(move |_| {
            if let Some(c) = weak.upgrade() { c.invalidate(); }
        });
        self.push_provider(ProviderSource::Css(CssSourceBinding::new(source, handler, priority)))
    }

    pub(crate) fn remove_css_provider(&self, source: &CssProvider) {
        let removed = {
            let mut s = self.inner.state.borrow_mut();
            s.providers
                .iter()
                .position(|p| p.css_source().is_some_and(|old| old.same_provider(source)))
                .map(|i| s.providers.remove(i))
        };
        if let Some(removed) = removed {
            self.forget_traversal();
            drop(removed);
            self.invalidate();
        }
    }

    fn push_provider(&self, source: ProviderSource) -> StyleProviderId {
        let id = StyleProviderId(OwnerId::new());
        self.commit(ChangeKind::Always, |s| s.providers.push(source));
        id
    }

    fn provider_sheets(&self) -> Vec<Arc<CssStylesheet>> {
        let mut sheets = self.screen_providers();
        sheets.extend(self.inner.state.borrow().providers.iter().map(ProviderSource::sheet));
        sheets
    }

    fn css_sources(&self) -> Vec<(WeakCssProvider, u64)> {
        let src = |p: &CssProvider| (p.downgrade(), p.revision());
        let mut sources: Vec<_> = self.inner.state.borrow().providers.iter().filter_map(ProviderSource::css_source).map(src).collect();
        let s = self.inner.services.borrow();
        if let (Some(screen), Some(env)) = (&s.screen, &s.environment) {
            sources.extend(
                env.0.providers.borrow().iter().filter(|e| &e.screen == screen).filter_map(|e| e.provider.css_source()).map(src),
            );
        }
        sources
    }

    pub fn invalidate(&self) { self.commit(ChangeKind::Always, |_| {}); }
    pub fn connect_changed(&self, callback: impl Fn(&()) + 'static) -> HandlerId { self.inner.changed.connect(callback) }
    crate::signal_methods! { pub disconnect disconnect_changed => [inner.changed]; }

    pub fn capture(&self) -> Result<StyleCapture, ToolkitError> {
        self.synchronize_owner()?;
        StyleCapture::resolve(self, StyleCapture::path(self, self.traversal_parent_path())?)
    }

    pub(crate) fn enter_children(&self) -> StyleTraversal {
        let depth = self.inner.traversal_depth.get();
        self.inner.traversal_depth.set(depth.saturating_add(1));
        StyleTraversal(self.clone())
    }

    fn traversal_parent_path(&self) -> Option<StylePath> {
        let parent = self.get_parent()?;
        if parent.inner.traversal_depth.get() == 0 {
            return None;
        }
        let epoch = TRAVERSAL_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
        if let Some((cached_epoch, path)) = parent.inner.traversal_cache.borrow().as_ref()
            && *cached_epoch == epoch
        {
            return Some((**path).clone());
        }
        let path = Rc::new(parent.style_path().ok()?);
        if parent.inner.traversal_depth.get() > 0 {
            *parent.inner.traversal_cache.borrow_mut() = Some((epoch, path.clone()));
        }
        Some((*path).clone())
    }

    fn forget_traversal(&self) {
        TRAVERSAL_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *self.inner.traversal_cache.borrow_mut() = None;
    }

    fn services_mut(&self) -> std::cell::RefMut<'_, StyleContextServices> {
        self.forget_traversal();
        self.inner.services.borrow_mut()
    }

    fn synchronize_owner(&self) -> Result<(), ToolkitError> {
        if let Some(w) = self.widget().filter(|w| !w.is_destroyed()) {
            w.synchronize_owned_style(self).map_err(|_| source_mismatch())?;
        }
        Ok(())
    }

    fn style_path(&self) -> Result<StylePath, ToolkitError> {
        self.synchronize_owner()?;
        StyleCapture::path(self, self.traversal_parent_path())
    }

    pub(crate) fn capture_named(&self, name: &str, flags: WidgetPathState) -> Result<StyleCapture, ToolkitError> {
        let mut capture = self.capture()?;
        let saved = !self.inner.state.borrow().saved.is_empty();
        let current = capture.leaf_node()?;
        let classes: Vec<&str> = current.classes().iter().map(String::as_str).collect();
        let mut state = flags.css_state();
        state.disabled |= current.state().disabled;
        let node = CssNode::new(name, current.id(), &classes, state)?;
        if saved {
            if let Some(last) = capture.nodes.last_mut() {
                *last = node;
            }
        } else {
            capture.push_node(node)?;
        }
        capture.recompute()?;
        Ok(capture)
    }

    fn commit(&self, kind: ChangeKind, change: impl FnOnce(&mut State)) {
        let saved_depth = {
            let mut s = self.inner.state.borrow_mut();
            change(&mut s);
            s.saved.len()
        };
        self.forget_traversal();
        self.deliver(kind, saved_depth);
    }

    fn deliver(&self, kind: ChangeKind, saved_depth: usize) {
        let silent = kind == ChangeKind::Silent
            || (matches!(kind, ChangeKind::State | ChangeKind::Transient) && saved_depth != 0);
        if silent || self.inner.in_changed.replace(true) {
            return;
        }
        if !self.inner.suppress_owner_redraw.get()
            && let Some(w) = self.widget().filter(|w| !w.is_destroyed())
        {
            let skip = kind == ChangeKind::State
                && self.get_state().bits() == w.get_state_flags().bits()
                && w.retained_style_context().is_some_and(|o| o.same_context(self));
            if !skip {
                let _ = w.queue_draw();
            }
        }
        self.inner.changed.emit(&());
        self.inner.in_changed.set(false);
    }

    fn widget_changed(&self, destroyed: bool) {
        self.forget_traversal();
        let saved_depth = {
            let mut s = self.inner.state.borrow_mut();
            if s.destroyed { return; }
            s.destroyed = destroyed;
            s.saved.len()
        };
        self.deliver(ChangeKind::Always, saved_depth);
    }

    fn css_siblings(&self, mode: CssSiblingsMode) -> Result<Option<CssSiblingData>, ToolkitError> {
        if mode == CssSiblingsMode::None { return Ok(None); }
        let Some(widget) = self.widget().filter(|w| !w.is_destroyed()) else { return Ok(None); };
        let Some(parent) = widget.checked_container_parent()? else { return Ok(None); };
        if let Some((nodes, pos)) = parent.observe_css_child(&widget)? {
            return Ok(Some(match mode {
                CssSiblingsMode::Full => CssSiblingData::Full(nodes, pos),
                _ => CssSiblingData::PositionOnly(pos),
            }));
        }
        if mode == CssSiblingsMode::PositionOnly {
            if let Some(owner) = parent.box_style_owner() {
                return match owner.css_child_position(&widget) {
                    Ok(pos) => Ok(Some(CssSiblingData::PositionOnly(pos))),
                    Err(ref e) if e.has_tag("widget box: missing child") => Ok(None),
                    Err(_) => Err(source_mismatch()),
                };
            }
        }
        let (nodes, pos) = if let Some(owner) = parent.paned_style_owner() {
            let o = owner.css_child_observation(&widget).map_err(|_| source_mismatch())?;
            (o.nodes, o.position)
        } else if let Some(owner) = parent.box_style_owner() {
            if owner.child_id_of(&widget).is_none() { return Ok(None); }
            let o = owner.css_child_observation(&widget).map_err(|_| source_mismatch())?;
            (o.nodes, o.position)
        } else if let Some(owner) = parent.menu_item_owner() {
            let o = owner.css_child_observation(&widget)?;
            (o.nodes, o.position)
        } else {
            return Ok(None);
        };
        Ok(pos.map(|pos| CssSiblingData::Full(nodes, pos)))
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum CssSiblingsMode { None, PositionOnly, Full }

enum CssSiblingData {
    PositionOnly(CssSiblingPosition),
    Full(Vec<CssNode>, CssSiblingPosition),
}

fn apply_siblings(node: &mut CssNode, siblings: Option<CssSiblingData>) -> Result<(), ToolkitError> {
    match siblings {
        None => Ok(()),
        Some(CssSiblingData::PositionOnly(pos)) => { node.set_sibling_position(Some(pos)); Ok(()) }
        Some(CssSiblingData::Full(nodes, pos)) => {
            if nodes.len() != pos.count() as usize { return Err(source_mismatch()); }
            node.set_owned_siblings(nodes, pos.index() as usize)?;
            Ok(())
        }
    }
}

impl StyleContext {
    pub(crate) fn computed_for_state(&self, flags: WidgetPathState) -> Result<CssComputedStyle, ToolkitError> {
        self.capture()?.computed_for_state_classes(flags, &[], &[])
    }

    pub fn get_color(&self, state: WidgetPathState) -> Result<ProfiledColor, ToolkitError> {
        self.color_property("color", state)
    }

    fn color_property(&self, prop: &'static str, state: WidgetPathState) -> Result<ProfiledColor, ToolkitError> {
        match self.get_property(prop, state)? {
            StylePropertyValue::Color(c) => Ok(c),
            _ => Err(source_mismatch()),
        }
    }

    pub(crate) fn get_padding(&self, state: WidgetPathState) -> Result<Border, ToolkitError> {
        Ok(signed_insets(self.computed_for_state(state)?.padding))
    }

    pub fn get_property(&self, property: &str, state: WidgetPathState) -> Result<StylePropertyValue, ToolkitError> {
        use StylePropertyValue::{BorderStyle, Color, CornerRadius, Insets, Length, Number};
        if property == "font" {
            return self.get_font(state).map(StylePropertyValue::Font);
        }
        if matches!(property, "-gtk-key-bindings" | "gtk-key-bindings") {
            return self.get_key_bindings(state).map(StylePropertyValue::KeyBindings);
        }
        if let Some(field) = property
            .strip_prefix("font-")
            .filter(|f| matches!(*f, "family" | "style" | "variant" | "weight" | "stretch"))
        {
            let font = self.get_font(state)?.unwrap_or_default();
            return Ok(match field {
                "family" => StylePropertyValue::FontFamilies(
                    font.family.iter().flat_map(|f| f.split(',')).map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()).collect(),
                ),
                "style" => StylePropertyValue::FontStyle(font.style),
                "variant" => StylePropertyValue::FontVariant(font.variant),
                "weight" => StylePropertyValue::FontWeight(font.weight),
                _ => StylePropertyValue::FontStretch(font.stretch),
            });
        }
        if property == CSS_ENGINE_PROPERTY {
            let extras = self.capture()?.extra_style_for_state(state)?;
            let name = extras.value(CSS_ENGINE_PROPERTY).filter(|n| !n.eq_ignore_ascii_case(CSS_ENGINE_NONE)).map(str::to_owned);
            return Ok(StylePropertyValue::Engine(name));
        }
        if css_property_is_untyped(property) {
            return Err(unsupported_property(property));
        }
        let c = self.computed_for_state(state)?;
        let px = |v: u32| Length(f64::from(v));
        Ok(match property {
            "opacity" => Number(c.opacity),
            "-gtk-dpi" => Number(c.dpi),
            "color" => Color(c.color),
            "caret-color" => Color(c.caret_color),
            "-gtk-secondary-caret-color" => Color(c.secondary_caret_color),
            "background-color" => Color(c.background),
            "box-shadow" => StylePropertyValue::BoxShadows(c.box_shadows),
            "border-image-slice" | "border-image-width" => {
                let [top, right, bottom, left] = if property == "border-image-slice" {
                    c.border_image.slices.map(CssBorderImageSlice::value)
                } else {
                    c.border_image.widths.map(CssBorderImageWidth::value)
                };
                Insets(rounded_border(CssBorderWidths { top, right, bottom, left }))
            }
            "background-image" => StylePropertyValue::BackgroundImage(c.background_image.clone()),
            "border-image-source" => StylePropertyValue::BorderImage(c.border_image_source.clone()),
            "border-color" | "border-top-color" => Color(c.border),
            "border-right-color" => Color(c.border_right),
            "border-bottom-color" => Color(c.border_bottom),
            "border-left-color" => Color(c.border_left),
            "border-radius" => Length(c.border_radii.top_left.x.resolve(BORDER_RADIUS_QUERY_PERCENT_BASE).trunc()),
            "border-top-left-radius" => CornerRadius(c.border_radii.top_left),
            "border-top-right-radius" => CornerRadius(c.border_radii.top_right),
            "border-bottom-right-radius" => CornerRadius(c.border_radii.bottom_right),
            "border-bottom-left-radius" => CornerRadius(c.border_radii.bottom_left),
            "border-width" => Insets(rounded_border(c.border_widths)),
            "border-top-width" => Length(c.border_widths.top.round()),
            "border-right-width" => Length(c.border_widths.right.round()),
            "border-bottom-width" => Length(c.border_widths.bottom.round()),
            "border-left-width" => Length(c.border_widths.left.round()),
            "border-style" | "border-top-style" => BorderStyle(c.border_styles.top),
            "border-right-style" => BorderStyle(c.border_styles.right),
            "border-bottom-style" => BorderStyle(c.border_styles.bottom),
            "border-left-style" => BorderStyle(c.border_styles.left),
            "-gtk-outline-top-left-radius" | "outline-top-left-radius" => CornerRadius(c.outline.radii.top_left),
            "-gtk-outline-top-right-radius" | "outline-top-right-radius" => CornerRadius(c.outline.radii.top_right),
            "-gtk-outline-bottom-right-radius" | "outline-bottom-right-radius" => CornerRadius(c.outline.radii.bottom_right),
            "-gtk-outline-bottom-left-radius" | "outline-bottom-left-radius" => CornerRadius(c.outline.radii.bottom_left),
            "outline-color" => Color(c.outline.color),
            "outline-width" => Length(c.outline.width.round()),
            "outline-offset" => Length(c.outline.offset.round()),
            "outline-style" => BorderStyle(c.outline.style),
            "min-width" => px(c.minimum_width),
            "min-height" => px(c.minimum_height),
            "font-size" => Length(c.font_size),
            "padding" => Insets(signed_insets(c.padding)),
            "margin" => Insets(signed_margin(c.margin)),
            "margin-left" => Length(f64::from(c.margin.left)),
            "margin-right" => Length(f64::from(c.margin.right)),
            "margin-top" => Length(f64::from(c.margin.top)),
            "margin-bottom" => Length(f64::from(c.margin.bottom)),
            "padding-left" => px(c.padding.left),
            "padding-right" => px(c.padding.right),
            "padding-top" => px(c.padding.top),
            "padding-bottom" => px(c.padding.bottom),
            _ => return Err(unsupported_property(property)),
        })
    }

    pub(crate) fn get_key_bindings(&self, state: WidgetPathState) -> Result<Vec<String>, ToolkitError> {
        self.capture()?.bindings_for_state(state)
    }
}

fn rounded_border(w: CssBorderWidths) -> Border {
    Border { left: w.left.round() as i16, right: w.right.round() as i16, top: w.top.round() as i16, bottom: w.bottom.round() as i16 }
}

fn signed_insets(v: WidgetPaintPadding) -> Border {
    let c = |n: u32| i16::try_from(n).unwrap_or(i16::MAX);
    Border { left: c(v.left), right: c(v.right), top: c(v.top), bottom: c(v.bottom) }
}

fn signed_margin(v: CssInsets) -> Border {
    let c = |n: i32| n.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    Border { left: c(v.left), right: c(v.right), top: c(v.top), bottom: c(v.bottom) }
}

#[derive(Clone)]
pub struct StyleCapture {
    contexts: Vec<StyleContext>,
    nodes: Vec<CssNode>,
    scopes: Vec<Vec<Arc<CssStylesheet>>>,
    style_inputs: Vec<CssStyleInputs>,
    style_owner_node: usize,
    sources: Vec<(WeakCssProvider, u64)>,
    computed: CssComputedStyle,
}

pub(crate) struct StyleValidationSnapshot {
    computed: CssComputedStyle,
    font: Vec<CssFontProperties>,
    style_inputs: Vec<CssStyleInputs>,
    bindings: Vec<String>,
}

impl StyleValidationSnapshot {
    pub(crate) fn matches(&self, capture: &StyleCapture) -> Result<bool, ToolkitError> {
        Ok(self.computed == capture.computed
            && self.style_inputs == capture.style_inputs
            && self.bindings == capture.binding_names(&capture.nodes)?
            && self.font == capture.font_properties()?)
    }

    pub(crate) fn changes(&self, capture: &StyleCapture) -> Option<CssStyleChange> {
        let mut changes = capture.computed.changes_from(&self.computed);
        let font_inputs_changed = self.style_inputs.len() != capture.style_inputs.len()
            || self.style_inputs.iter().zip(&capture.style_inputs).any(|(a, b)| a.font != b.font);
        if font_inputs_changed || self.font != capture.font_properties().ok()? {
            changes.font = true;
            changes.text = true;
            changes.size = true;
            changes.clip = true;
            changes.redraw = true;
        }
        Some(changes)
    }
}

static TRAVERSAL_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) struct StyleTraversal(StyleContext);
impl Drop for StyleTraversal {
    fn drop(&mut self) {
        let next = self.0.inner.traversal_depth.get().saturating_sub(1);
        self.0.inner.traversal_depth.set(next);
        if next == 0 {
            *self.0.inner.traversal_cache.borrow_mut() = None;
        }
    }
}

#[derive(Clone)]
struct StylePath {
    contexts: Vec<StyleContext>,
    nodes: Vec<CssNode>,
    scopes: Vec<Vec<Arc<CssStylesheet>>>,
    style_inputs: Vec<CssStyleInputs>,
    sources: Vec<(WeakCssProvider, u64)>,
    siblings_mode: CssSiblingsMode,
}

impl StyleCapture {
    fn path(leaf: &StyleContext, parent: Option<StylePath>) -> Result<StylePath, ToolkitError> {
        let siblings_mode = leaf.siblings_mode();
        let parent = parent.filter(|c| {
            c.siblings_mode >= siblings_mode
                && c.contexts.last().is_some_and(|last| {
                    leaf.get_parent().is_some_and(|a| a.same_context(last))
                        && last.inner.state.borrow().saved.is_empty()
                })
        });
        let (contexts, mut nodes, mut scopes, mut style_inputs, mut sources) = match parent {
            Some(mut p) => {
                p.contexts.push(leaf.clone());
                (p.contexts, p.nodes, p.scopes, p.style_inputs, p.sources)
            }
            None => {
                let mut contexts = vec![leaf.clone()];
                while let Some(p) = contexts.last().and_then(StyleContext::get_parent) {
                    contexts.push(p);
                }
                contexts.reverse();
                (contexts, Vec::new(), Vec::new(), Vec::new(), Vec::new())
            }
        };
        for ctx in &contexts[nodes.len()..] {
            let defaults = ctx.style_inputs()?;
            let providers = ctx.provider_sheets();
            let siblings = ctx.css_siblings(siblings_mode)?;
            sources.extend(ctx.css_sources());
            let s = ctx.inner.state.borrow();
            let path_leaf = match &s.path {
                Some(path) => path.css_nodes()?.pop(),
                None => None,
            };
            let mut root = s.saved.first().map_or(&s.node, |n| &n.node).clone();
            if let Some(pnode) = &path_leaf {
                root.inherit_siblings(pnode);
                for class in pnode.classes() {
                    root.add_class(class)?;
                }
            }
            apply_siblings(&mut root, siblings)?;
            nodes.push(root);
            style_inputs.push(defaults.clone());
            scopes.push(providers.clone());
            if ctx.same_context(leaf) && !s.saved.is_empty() {
                nodes.push(s.node.clone());
                style_inputs.push(defaults);
                scopes.push(providers);
            }
        }
        Ok(StylePath { contexts, nodes, scopes, style_inputs, sources, siblings_mode })
    }

    fn resolve(leaf: &StyleContext, path: StylePath) -> Result<Self, ToolkitError> {
        let StylePath { contexts, nodes, scopes, style_inputs, sources, .. } = path;
        let computed = memoized_style(Some(leaf), &scopes, &nodes, &style_inputs)?;
        let mut capture = Self {
            contexts,
            style_owner_node: nodes.len() - 1,
            nodes,
            scopes,
            style_inputs,
            sources,
            computed,
        };
        if capture.computed.background_image.is_some() {
            capture.computed = capture.with_images(capture.computed.clone());
        }
        leaf.animate("", &mut capture);
        Ok(capture)
    }

    fn extra_style_for_nodes(&self, nodes: &[CssNode]) -> Result<CssExtraStyle, ToolkitError> {
        let scopes = borrow_scopes(&self.scopes);
        let slices: Vec<&[&CssStylesheet]> = scopes.iter().map(Vec::as_slice).collect();
        Ok(resolve_css_extras(&slices, nodes)?)
    }

    fn extra_style_for_state(&self, flags: WidgetPathState) -> Result<CssExtraStyle, ToolkitError> {
        let mut nodes = self.nodes.clone();
        nodes.last_mut().ok_or_else(source_mismatch)?.set_state(flags.css_state());
        self.extra_style_for_nodes(&nodes)
    }

    fn leaf_node(&self) -> Result<&CssNode, ToolkitError> {
        self.nodes.last().ok_or_else(source_mismatch)
    }

    fn push_node(&mut self, node: CssNode) -> Result<(), ToolkitError> {
        self.style_inputs.push(self.style_inputs.last().cloned().ok_or_else(source_mismatch)?);
        self.scopes.push(self.scopes.last().cloned().ok_or_else(source_mismatch)?);
        self.nodes.push(node);
        Ok(())
    }

    pub(crate) fn icon_image_source(&self, reference: CssIconImageReference) -> Result<CssImageSource, ToolkitError> {
        Ok(self.scopes.iter().flatten().find_map(|s| s.icon_image_source(reference)).ok_or_else(source_mismatch)??)
    }

    pub(crate) fn report_image_error(
        &self,
        reference: CssImageReference,
        url: &CssImageUrl,
        error: &dyn fmt::Display,
    ) -> Result<bool, ToolkitError> {
        for (weak, revision) in &self.sources {
            let source = weak.upgrade().ok_or_else(source_mismatch)?;
            if !source.owns_image(reference) { continue; }
            if source.revision() != *revision { return Err(source_mismatch()); }
            source.report_image_error(reference, *revision, css_image_load_error(url, error))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn image_url(&self, reference: CssImageReference) -> Result<CssImageUrl, ToolkitError> {
        self.scopes.iter().flatten().find_map(|s| s.image_url(reference)).cloned().ok_or_else(source_mismatch)
    }

    pub(crate) fn validation_snapshot(&self) -> Result<StyleValidationSnapshot, ToolkitError> {
        Ok(StyleValidationSnapshot {
            computed: self.computed.clone(),
            font: self.font_properties()?,
            style_inputs: self.style_inputs.clone(),
            bindings: self.binding_names(&self.nodes)?,
        })
    }

    fn font_properties(&self) -> Result<Vec<CssFontProperties>, ToolkitError> {
        let mut inherited = TextFontDescription {
            family: self.style_inputs.first().map(|d| d.font.family.clone()),
            ..Default::default()
        };
        let mut result = Vec::with_capacity(self.nodes.len());
        for (index, scope) in self.scopes.iter().enumerate() {
            let providers: Vec<_> = scope.iter().map(Arc::as_ref).collect();
            let props = resolve_css_font_properties(&providers, &self.nodes[..=index], &inherited, &self.style_inputs[index].font, None)?;
            props.apply(&mut inherited);
            result.push(props);
        }
        Ok(result)
    }

    fn bindings_for_state(&self, flags: WidgetPathState) -> Result<Vec<String>, ToolkitError> {
        let mut nodes = self.nodes.clone();
        if let Some(last) = nodes.last_mut() { last.set_state(flags.css_state()); }
        self.binding_names(&nodes)
    }

    fn binding_names(&self, nodes: &[CssNode]) -> Result<Vec<String>, ToolkitError> {
        let borrowed = borrow_scopes(&self.scopes);
        let slices: Vec<&[&CssStylesheet]> = borrowed.iter().map(Vec::as_slice).collect();
        Ok(resolve_css_bindings_scoped(&slices, nodes)?)
    }

    pub(crate) fn computed_for_state_classes(
        &self,
        flags: WidgetPathState,
        remove: &[&str],
        add: &[&str],
    ) -> Result<CssComputedStyle, ToolkitError> {
        let mut nodes = self.nodes.clone();
        let last = nodes.last_mut().ok_or_else(source_mismatch)?;
        last.set_state(flags.css_state());
        for class in remove { last.remove_class(class); }
        for class in add { last.add_class(class)?; }
        let computed = memoized_style(self.contexts.last(), &self.scopes, &nodes, &self.style_inputs)?;
        Ok(self.with_images(computed))
    }

    fn keyframe_styles(&self, name: &str) -> Option<CssKeyframeStyles> {
        let mut sheets: Vec<&Arc<CssStylesheet>> = self.scopes.last()?.iter().collect();
        sheets.reverse();
        sheets.sort_by_key(|s| std::cmp::Reverse(s.priority()));
        let frames = sheets.into_iter().find_map(|s| s.keyframe_sheets(name))?;
        let mut styles = Vec::with_capacity(frames.len());
        for (offset, sheet, props) in frames {
            let mut scopes = self.scopes.clone();
            scopes.last_mut()?.push(Arc::new(sheet));
            let (computed, _) = compute_style(&scopes, &self.nodes, &self.style_inputs, None).ok()?;
            styles.push((offset, computed, props));
        }
        Some(CssKeyframeStyles { frames: styles })
    }

    pub(crate) fn image_services(&self) -> CssImageServices {
        let leaf = self.contexts.last();
        let env = leaf.and_then(StyleContext::get_style_environment);
        CssImageServices {
            resources: env
                .as_ref()
                .and_then(|e| e.0.image_resources.borrow().clone())
                .or_else(|| Some(crate::resource_registry::ResourceRegistry::get_default().namespace())),
            icon_theme: env.as_ref().and_then(|e| e.0.icon_theme.borrow().as_ref().map(|b| b.source.clone())),
            scale: leaf.map_or(1, |l| l.get_scale().max(1).unsigned_abs()),
        }
    }

    fn with_images(&self, mut computed: CssComputedStyle) -> CssComputedStyle {
        let Some(image) = computed.background_image.as_mut() else { return computed; };
        let services = self.image_services();
        for url in image.urls() {
            if let Err(err) = url.load(services.resources.as_ref()) {
                let _ = self.report_image_error(url.reference(), url.url(), &err);
            }
        }
        image.attach_services(&services);
        computed
    }

    pub fn child(mut self, name: &str, classes: &[&str], flags: WidgetPathState) -> Result<Self, ToolkitError> {
        self.push_node(CssNode::new(name, None, classes, flags.css_state())?)?;
        self.recompute()?;
        if let Some(leaf) = self.contexts.last().cloned() {
            let key = self.nodes[self.style_owner_node + 1..]
                .iter()
                .map(|n| format!("{}.{}", n.name(), n.classes().join(".")))
                .collect::<Vec<_>>()
                .join("/");
            leaf.animate(&key, &mut self);
        }
        Ok(self)
    }

    pub(crate) fn with_siblings(
        mut self,
        siblings: &[CssNode],
        position: CssSiblingPosition,
        _flags: WidgetPathState,
    ) -> Result<Self, ToolkitError> {
        if siblings.len() != position.count() as usize {
            return Err(source_mismatch());
        }
        self.nodes.last_mut().ok_or_else(source_mismatch)?.set_siblings(siblings, position.index() as usize)?;
        self.recompute()?;
        Ok(self)
    }

    fn recompute(&mut self) -> Result<(), ToolkitError> {
        let computed = memoized_style(self.contexts.last(), &self.scopes, &self.nodes, &self.style_inputs)?;
        self.computed = self.with_images(computed);
        Ok(())
    }

    pub(crate) fn opacity(&self) -> f64 { self.computed.opacity }
    pub fn computed(&self) -> CssComputedStyle { self.computed.clone() }
    pub(crate) fn paint_style(&self, base: WidgetPaintStyle) -> Result<WidgetPaintStyle, ToolkitError> {
        Ok(self.computed.apply_to_paint(base)?)
    }
}

fn borrow_scopes(scopes: &[Vec<Arc<CssStylesheet>>]) -> Vec<Vec<&CssStylesheet>> {
    scopes.iter().map(|s| s.iter().map(Arc::as_ref).collect()).collect()
}

pub(crate) struct StyleChild(Rc<StyleChildInner>);

struct StyleChildInner {
    parent: StyleContext,
    name: String,
    classes: Vec<String>,
    flags: Cell<WidgetPathState>,
    watches: RefCell<Vec<(WeakHandle<StyleContext>, HandlerId)>>,
    changed: Signal<()>,
}

impl Drop for StyleChildInner {
    fn drop(&mut self) {
        for (ctx, h) in self.watches.get_mut().drain(..) {
            if let Some(ctx) = ctx.upgrade() { ctx.disconnect_changed(h); }
        }
    }
}

impl StyleContext {
    pub(crate) fn named_child(&self, name: &str, classes: &[&str], flags: WidgetPathState) -> Result<StyleChild, ToolkitError> {
        CssNode::new(name, None, classes, flags.css_state())?;
        let child = StyleChild(Rc::new(StyleChildInner {
            parent: self.clone(),
            name: name.to_owned(),
            classes: classes.iter().map(|c| (*c).to_owned()).collect(),
            flags: Cell::new(flags),
            watches: RefCell::new(Vec::new()),
            changed: Signal::new(),
        }));
        let weak = Rc::downgrade(&child.0);
        let mut watches = Vec::new();
        let mut current = Some(self.clone());
        while let Some(ctx) = current {
            let w = weak.clone();
            let h = ctx.connect_changed(move |_| {
                if let Some(inner) = w.upgrade() { StyleChild(inner).parent_changed(); }
            });
            watches.push((ctx.downgrade(), h));
            current = ctx.get_parent();
        }
        *child.0.watches.borrow_mut() = watches;
        Ok(child)
    }
}

impl StyleChild {
    fn synchronize_flags(&self) {
        if let Some(flags) = self.0.parent.widget().and_then(|w| WidgetPathState::from_bits(w.get_state_flags().bits()).ok()) {
            self.0.flags.set(flags);
        }
    }

    fn parent_changed(&self) {
        self.synchronize_flags();
        self.0.changed.emit(&());
    }

    pub fn connect_changed(&self, callback: impl Fn(&()) + 'static) -> HandlerId { self.0.changed.connect(callback) }
    pub fn disconnect_changed(&self, handler: HandlerId) { self.0.changed.disconnect(handler); }

    pub(crate) fn detach(&self) {
        for (ctx, h) in self.0.watches.borrow_mut().drain(..) {
            if let Some(ctx) = ctx.upgrade() { ctx.disconnect_changed(h); }
        }
    }

    pub fn capture(&self) -> Result<StyleCapture, ToolkitError> {
        self.synchronize_flags();
        let classes: Vec<&str> = self.0.classes.iter().map(String::as_str).collect();
        self.0.parent.capture()?.child(&self.0.name, &classes, self.0.flags.get())
    }
}

struct StyleComputeEntry {
    scopes: Vec<Vec<Arc<CssStylesheet>>>,
    nodes: Vec<CssNode>,
    style_inputs: Vec<CssStyleInputs>,
    computed: Rc<CssComputedStyle>,
    cascade: Rc<CssCascade>,
}

impl StyleComputeEntry {
    fn matches(&self, scopes: &[Vec<Arc<CssStylesheet>>], nodes: &[CssNode], inputs: &[CssStyleInputs]) -> bool {
        self.scopes.len() == scopes.len()
            && self.scopes.iter().zip(scopes).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y)))
            && self.nodes == nodes
            && self.style_inputs == inputs
    }
}

fn memoized_style(
    leaf: Option<&StyleContext>,
    scopes: &[Vec<Arc<CssStylesheet>>],
    nodes: &[CssNode],
    inputs: &[CssStyleInputs],
) -> Result<CssComputedStyle, ToolkitError> {
    let Some(leaf) = leaf else {
        return Ok(compute_style(scopes, nodes, inputs, None)?.0);
    };
    {
        let mut memo = leaf.inner.computed_memo.borrow_mut();
        if let Some(idx) = memo.iter().position(|e| e.matches(scopes, nodes, inputs)) {
            if idx != 0 { memo[..=idx].rotate_right(1); }
            return Ok((*memo[0].computed).clone());
        }
    }
    let resume = leaf.get_parent().and_then(|parent| {
        parent.inner.computed_memo.borrow().iter().find(|e| {
            let d = e.cascade.depth();
            d < nodes.len() && e.matches(&scopes[..d], &nodes[..d], &inputs[..d])
        }).map(|e| e.cascade.clone())
    });
    let (computed, cascade) = compute_style(scopes, nodes, inputs, resume.as_deref())?;
    let mut memo = leaf.inner.computed_memo.borrow_mut();
    memo.truncate(STYLE_COMPUTE_MEMO_ENTRIES - 1);
    memo.insert(0, StyleComputeEntry {
        scopes: scopes.to_vec(),
        nodes: nodes.to_vec(),
        style_inputs: inputs.to_vec(),
        computed: Rc::new(computed.clone()),
        cascade: Rc::new(cascade),
    });
    Ok(computed)
}

fn compute_style(
    scopes: &[Vec<Arc<CssStylesheet>>],
    nodes: &[CssNode],
    inputs: &[CssStyleInputs],
    resume: Option<&CssCascade>,
) -> Result<(CssComputedStyle, CssCascade), ToolkitError> {
    let borrowed = borrow_scopes(scopes);
    let slices: Vec<&[&CssStylesheet]> = borrowed.iter().map(Vec::as_slice).collect();
    let overrides: Vec<Option<CssPropertyOverride>> = vec![None; nodes.len()];
    let cascade = resolve_css_scoped_resuming(&slices, &overrides, inputs, nodes, resume)?;
    Ok((cascade.computed().clone(), cascade))
}

struct StyleContextServices {
    screen: Option<GdkScreen>,
    environment: Option<StyleEnvironment>,
    clock: Option<GdkFrameClock>,
    registry: StylePropertyRegistry,
    settings: Option<StyleFontSettings>,
    text_screen: Option<StyleFontScreen>,
    animators: BTreeMap<String, Box<StyleAnimator>>,
    animation_tick: Option<StyleAnimationTick>,
    font_name: Option<(String, StyleFontNameDefaults)>,
}

#[derive(Clone, Default)]
struct StyleFontNameDefaults {
    family: Option<String>,
    size: Option<(f64, bool)>,
}

struct StyleAnimationTick { clock: GdkFrameClock, handler: HandlerId }
impl Drop for StyleAnimationTick {
    fn drop(&mut self) { self.clock.disconnect(self.handler); let _ = self.clock.end_updating(); }
}

struct StyleFontScreen { source: GdkNativeScreen, handler: HandlerId }
impl Drop for StyleFontScreen { fn drop(&mut self) { self.source.disconnect(self.handler); } }

struct StyleFontSettings { source: Settings, handler: HandlerId }
impl Drop for StyleFontSettings { fn drop(&mut self) { self.source.disconnect(self.handler); } }

impl Default for StyleContextServices {
    fn default() -> Self {
        Self {
            screen: None,
            environment: None,
            clock: None,
            registry: StylePropertyRegistry::with_paint_properties(),
            settings: None,
            text_screen: None,
            animators: BTreeMap::new(),
            animation_tick: None,
            font_name: None,
        }
    }
}

struct ScreenProvider {
    screen: GdkScreen,
    provider: ProviderSource,
}

const CONTROL_DEFAULTS: &str = "
    window { background-color: #edeef0; color: #202329; font-size: 14px; }
    window.popup { background-color: transparent; }
    frame > border { border: 1px solid rgba(128,128,128,0.55); padding: 5px; }
    frame > border.flat { border: 0; padding: 0; }
    menu { background-color: #fcfdff; color: #202329; border: 1px solid #aeb8c6; border-radius: 8px; padding: 6px; min-width: 144px; }
    menuitem { background-color: transparent; color: #202329; border-radius: 6px; padding: 4px 10px; min-height: 24px; margin: 1px 0; }
    menuitem:hover, menuitem:selected { background-color: #d0e4fb; color: #1d2734; }
    menuitem accelerator { color: #5b6575; }
    menuitem arrow { min-width: 12px; min-height: 12px; margin-left: 8px; color: #202329; }
    menuitem arrow.left { margin-left: 0; margin-right: 8px; }
    menuitem:disabled, menuitem:disabled label, menuitem:disabled accelerator, menuitem:disabled arrow { color: #8c93a0; }
    menu separator { min-height: 1px; background-color: #dde1e8; margin: 4px 6px; }
    menubar { background-color: #eef0f4; color: #202329; border-bottom: 1px solid #ccd1da; padding: 4px 12px 0 12px; min-height: 36px; }
    menubar > menuitem { background-color: transparent; color: #202329; border: 1px solid transparent; border-bottom-width: 0; border-radius: 6px 6px 0 0; padding: 5px 12px; min-height: 26px; margin: 0 1px; }
    menubar > menuitem:hover { background-color: #e3ecf8; border-color: transparent; border-radius: 6px; }
    menubar > menuitem:selected { background-color: #d7e7fa; color: #1d2734; border-color: #6a99d5; border-bottom-width: 0; border-radius: 6px 6px 0 0; }
    notebook > header { background-color: transparent; border-width: 0; padding: 0; }
    notebook > stack { background-color: #fcfdff; color: #202329; border: 1px solid #b4bcc8; border-radius: 8px; }
    notebook tab { background-color: #e6eaf1; color: #202329; border-radius: 3px 3px 0 0; padding: 8px 18px; border-width: 0; }
    notebook tab label { color: #202329; }
    notebook tab:hover { background-color: #dce7f7; color: #202329; }
    notebook tab:checked, notebook tab:checked label { background-color: #fcfdff; color: #1f2836; font-weight: bold; }
    button, entry, combobox { border-radius: 8px; }
    button, entry { background-color: #ffffff; color: #202329; border: 1px solid #abb2be; padding: 5px 9px; }
    button { background-color: @button_face; border-color: @border_default; }
    button:hover { background-color: #d8e5f8; border-color: #3869bb; }
    button:active { background-color: #bfd6f6; border-color: #2b5499; }
    button:checked { background-color: #ced9eb; border-color: #41659f; color: #243a60; }
    button:checked label { color: #243a60; }
    button:focus, entry:focus { border-color: #3869bb; }
    button:disabled, entry:disabled { color: #8c93a0; background-color: #f3f4f6; }
    button:disabled:checked, button:disabled:checked label { color: #64738b; }
    treeview#fileList { background-color: #ffffff; color: #202329; }
    treeview#fileList:selected { background-color: #bfd6fb; color: #10274a; }
    separator#fileRule { min-height: 1px; background-color: rgba(128,128,128,0.35); }
    paned > separator { min-width: 1px; min-height: 1px; background-color: #abb2be; }
    paned > separator:hover, paned > separator:selected { background-color: #3869bb; }
    button#fileFilter { padding: 3px 8px; }
    checkbutton#fileToggle { padding: 6px 9px; }
    label#placesHeading { font-weight: bold; padding: 0 9px; }
    button#placeRow, button#fileMenuItem { background-color: transparent; border: 0; padding: 7px 10px; border-radius: 6px; }
    button#placeRow { padding: 6px 10px; }
    button#placeRow:hover, button#fileMenuItem:hover, button#fileMenuItem:focus, button#fileColumn:hover { background-color: #d8e5f8; }
    button#placeRow:focus { background-color: rgba(56,105,187,0.10); }
    button#placeRow:selected, button#placeRow:active { background-color: #bfd6fb; color: #10274a; }
    button#fileColumn { background-color: #f3f4f6; border: 0; border-radius: 0; border-bottom: 1px solid #d5d7dc; border-right: 1px solid #e4e6ea; padding: 6px 10px; font-weight: bold; }
    textview, text { background-color: #ffffff; color: #202329; }
    textview selection, text selection, entry selection { background-color: #bfd6fb; color: #10274a; }
    scrollbar { background-color: #f3f4f5; }
    scrollbar button { min-width: 12px; min-height: 12px; padding: 1px; border: 0; border-radius: 0; background-color: transparent; }
    scrollbar button:hover { background-color: #e2e5ea; border: 0; }
    scrollbar button:active { background-color: #cfd4dc; border: 0; }
    switch { background-color: #8a9099; border-radius: 10px; padding: 2px; }
    switch:checked { background-color: #316bca; }
    switch slider { background-color: #ffffff; border-radius: 8px; }
    scrollbar slider { background-color: #8a9099; min-width: 8px; min-height: 8px; border-radius: 4px; }
    scrollbar.vertical slider { min-height: 20px; }
    scrollbar.horizontal slider { min-width: 20px; }
    scrollbar:hover slider { background-color: #687789; }
    check { border-radius: 4px; }
    progressbar trough, progressbar progress { border-radius: 50px; }
    progressbar trough { background-color: #cbd2de; background-image: linear-gradient(to bottom, #b6c2d2, #cbd2de 46%, #e2e8f1); }
    progressbar progress { background-color: #0066cc; }
    progressbar.horizontal trough, progressbar.horizontal progress { min-height: 25px; }
    progressbar.vertical trough, progressbar.vertical progress { min-width: 25px; }
    window.csd.default-decoration, window.solid-csd.default-decoration { border-radius: 20px; background-color: #edf0f3; background-image: linear-gradient(180deg, #fbfcfd, #edf0f3 50%, #d6dbe2); color: #282b31; }
    window.csd.default-decoration.maximized, window.csd.default-decoration.fullscreen, window.solid-csd.default-decoration.maximized, window.solid-csd.default-decoration.fullscreen { border-radius: 0px; }
    headerbar, .titlebar { padding: 0 6px; min-height: 46px; border: 0; border-bottom: 1px solid #bfb8b1; color: #2e3436; background-color: #dfdcd8; background-image: linear-gradient(to top, #dad6d2, #e1dedb); box-shadow: inset 0 1px rgba(255, 255, 255, 0.8); }
    headerbar:backdrop, .titlebar:backdrop { border-bottom-color: #d5d0cc; color: #929595; background-color: #f6f5f4; background-image: none; }
    headerbar .title { padding: 0 12px; font-weight: bold; }
    headerbar.default-decoration { min-height: 47px; padding: 0; border: 0px solid transparent; border-bottom: 1px solid rgba(56, 59, 68, 0.20); border-radius: 20px 20px 0px 0px; color: #282b31; background-color: #e8e8e9; background-image: linear-gradient(180deg, #e8e8e9, #d9dadd); box-shadow: 0px 1px 0px rgba(255, 255, 255, 0.64); }
    headerbar.default-decoration:backdrop { background-color: #eeeff1; background-image: none; color: #6e737e; }
    headerbar.default-decoration .title { font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif; font-size: 16px; font-weight: 700; letter-spacing: -0.24px; color: #282b31; padding: 0; }
    headerbar.default-decoration.compact .title { font-size: 15px; letter-spacing: -0.22px; }
    headerbar.default-decoration:backdrop .title { color: #6e737e; }
    button.titlebutton { border: 1px solid transparent; border-radius: 9999px; padding: 6px; margin: 0 2px; min-width: 0; min-height: 0; color: #2e3436; background-color: transparent; background-image: none; box-shadow: none; }
    button.titlebutton:backdrop { color: #929595; }
    button.titlebutton:hover { border-color: #cdc7c2; background-color: #f6f5f4; }
    button.titlebutton:active { border-color: #cdc7c2; background-color: #d6d1cd; }
    headerbar.default-decoration button.titlebutton { min-width: 27px; min-height: 27px; padding: 0; margin: 0; border: 0px solid transparent; border-radius: 9999px; color: #262932; background-color: rgba(255, 255, 255, 0.48); background-image: none; box-shadow: inset 0px 1px 0px rgba(255, 255, 255, 0.32), 0px 1px 2px rgba(36, 38, 51, 0.035); transition-property: background-color, color; transition-duration: 140ms; transition-timing-function: ease; }
    headerbar.default-decoration button.titlebutton:hover { background-color: rgba(255, 255, 255, 0.94); border: 0px solid transparent; }
    headerbar.default-decoration button.titlebutton:active { background-color: rgba(232, 232, 232, 0.94); border: 0px solid transparent; }
    headerbar.default-decoration button.titlebutton.close:hover { background-color: #c43d4a; color: #ffffff; border: 0px solid transparent; }
    headerbar.default-decoration button.titlebutton.close:hover image { color: #ffffff; }
    headerbar.default-decoration button.titlebutton.close:active { background-color: #b23743; color: #ffffff; border: 0px solid transparent; }
    headerbar.default-decoration button.titlebutton.close:active image { color: #ffffff; }
    headerbar.default-decoration button.titlebutton:focus { outline-color: #4667a0; outline-style: solid; outline-width: 2px; outline-offset: 1px; border: 0px solid transparent; }
    headerbar.default-decoration button.titlebutton:backdrop { color: #6e737e; }
    label.section-heading { font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -0.15px; color: #2b3039; background-color: transparent; }
";

struct StyleEnvironmentInner {
    defaults: Arc<CssStylesheet>,
    providers: RefCell<Vec<ScreenProvider>>,
    contexts: RefCell<Vec<WeakHandle<StyleContext>>>,
    image_resources: RefCell<Option<ImageResourceNamespace>>,
    icon_theme: RefCell<Option<StyleIconTheme>>,
}

struct StyleIconTheme { source: IconTheme, handler: HandlerId }
impl Drop for StyleIconTheme { fn drop(&mut self) { self.source.disconnect_changed(self.handler); } }

#[derive(Clone)]
pub struct StyleEnvironment(Rc<StyleEnvironmentInner>);

impl Default for StyleEnvironment {
    fn default() -> Self { Self::new() }
}

impl StyleEnvironment {
    pub fn bind_style_engine(&self, screen: &GdkScreen, engine: &StyleEngine) -> StyleScreenProviderId {
        engine.bind_screen(self, screen)
    }

    pub fn new() -> Self {
        static DEFAULTS: std::sync::LazyLock<String> = std::sync::LazyLock::new(||
            crate::theme::Theme::light().with_button_defaults(CONTROL_DEFAULTS));
        Self(Rc::new(StyleEnvironmentInner {
            defaults: Arc::new(CssStylesheet::parse(&DEFAULTS, 0).expect("built-in HexTk CSS")),
            providers: RefCell::new(Vec::new()),
            contexts: RefCell::new(Vec::new()),
            image_resources: RefCell::new(None),
            icon_theme: RefCell::new(None),
        }))
    }

    pub fn set_image_resources(&self, resources: Option<&ImageResourceNamespace>) {
        *self.0.image_resources.borrow_mut() = resources.cloned();
        self.invalidate_contexts();
    }

    pub fn set_icon_theme(&self, theme: Option<&IconTheme>) {
        let binding = theme.map(|source| {
            let weak = Rc::downgrade(&self.0);
            let handler = source.connect_changed(move |_| {
                if let Some(inner) = weak.upgrade() { StyleEnvironment(inner).invalidate_contexts(); }
            });
            StyleIconTheme { source: source.clone(), handler }
        });
        drop(self.0.icon_theme.replace(binding));
        self.invalidate_contexts();
    }

    fn invalidate_contexts(&self) {
        let contexts: Vec<_> = self.0.contexts.borrow().iter().filter_map(WeakHandle::upgrade).collect();
        for ctx in contexts {
            if ctx.get_style_environment().is_some_and(|c| Rc::ptr_eq(&self.0, &c.0)) {
                ctx.invalidate();
            }
        }
    }

    pub fn add_css_provider_for_screen(&self, screen: &GdkScreen, source: &CssProvider, priority: u32) -> StyleScreenProviderId {
        self.remove_css_provider_for_screen(screen, source);
        let (weak, refreshed) = (Rc::downgrade(&self.0), screen.clone());
        let handler = source.connect_changed(move |_| {
            if let Some(inner) = weak.upgrade() { StyleEnvironment(inner).invalidate_screen(&refreshed); }
        });
        let id = StyleScreenProviderId(OwnerId::new());
        self.0.providers.borrow_mut().push(ScreenProvider {
            screen: screen.clone(),
            provider: ProviderSource::Css(CssSourceBinding::new(source, handler, priority)),
        });
        self.invalidate_screen(screen);
        id
    }

    pub fn remove_css_provider_for_screen(&self, screen: &GdkScreen, source: &CssProvider) {
        let removed = {
            let mut providers = self.0.providers.borrow_mut();
            providers
                .iter()
                .position(|e| &e.screen == screen && e.provider.css_source().is_some_and(|o| o.same_provider(source)))
                .map(|i| providers.remove(i))
        };
        if let Some(removed) = removed {
            drop(removed);
            self.invalidate_screen(screen);
        }
    }

    pub(crate) fn reset_widgets(&self, screen: &GdkScreen) {
        self.invalidate_screen(screen);
    }

    fn invalidate_screen(&self, screen: &GdkScreen) {
        let contexts: Vec<_> = {
            let mut c = self.0.contexts.borrow_mut();
            c.retain(WeakHandle::is_alive);
            c.iter().filter_map(WeakHandle::upgrade).collect()
        };
        for ctx in contexts {
            let matches = {
                let s = ctx.inner.services.borrow();
                s.screen.as_ref() == Some(screen) && s.environment.as_ref().is_some_and(|e| Rc::ptr_eq(&e.0, &self.0))
            };
            if matches { ctx.invalidate(); }
        }
    }

    fn register(&self, context: &StyleContext) {
        let mut contexts = self.0.contexts.borrow_mut();
        contexts.retain(WeakHandle::is_alive);
        let weak = context.downgrade();
        if !contexts.iter().any(|k| k.ptr_eq(&weak)) {
            contexts.push(weak);
        }
    }
}

impl StyleContext {
    pub fn set_screen(&self, screen: Option<&GdkScreen>, environment: Option<&StyleEnvironment>) {
        if screen.is_none() { return; }
        let unchanged = {
            let s = self.inner.services.borrow();
            let same_env = match (&s.environment, environment) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a.0, &b.0),
                (None, None) => true,
                _ => false,
            };
            s.screen.as_ref() == screen && same_env
        };
        if unchanged { return; }
        if let Some(env) = environment { env.register(self); }
        {
            let mut s = self.services_mut();
            s.screen = screen.cloned();
            s.environment = environment.cloned();
        }
        self.invalidate();
    }

    pub(crate) fn get_screen(&self) -> Option<GdkScreen> { self.inner.services.borrow().screen.clone() }
    pub(crate) fn get_style_environment(&self) -> Option<StyleEnvironment> { self.inner.services.borrow().environment.clone() }
    pub(crate) fn get_frame_clock(&self) -> Option<GdkFrameClock> { self.inner.services.borrow().clock.clone() }

    fn any_sheet(&self, mut predicate: impl FnMut(&CssStylesheet) -> bool) -> bool {
        let mut current = Some(self.clone());
        while let Some(ctx) = current {
            {
                let s = ctx.inner.services.borrow();
                if let (Some(screen), Some(env)) = (&s.screen, &s.environment) {
                    if predicate(&env.0.defaults)
                        || env.0.providers.borrow().iter().filter(|e| &e.screen == screen).any(|e| predicate(&e.provider.sheet()))
                    {
                        return true;
                    }
                }
            }
            if ctx.inner.state.borrow().providers.iter().any(|p| predicate(&p.sheet())) {
                return true;
            }
            current = ctx.get_parent();
        }
        false
    }

    pub(crate) fn may_use_css_opacity(&self) -> bool { self.any_sheet(CssStylesheet::uses_opacity) }

    fn siblings_mode(&self) -> CssSiblingsMode {
        let mut mode = CssSiblingsMode::None;
        let _ = self.any_sheet(|sheet| {
            if sheet.uses_sibling_nodes() { mode = CssSiblingsMode::Full; return true; }
            if sheet.uses_sibling_position() { mode = CssSiblingsMode::PositionOnly; }
            false
        });
        mode
    }

    fn screen_providers(&self) -> Vec<Arc<CssStylesheet>> {
        let s = self.inner.services.borrow();
        let (Some(screen), Some(env)) = (&s.screen, &s.environment) else { return Vec::new(); };
        std::iter::once(env.0.defaults.clone())
            .chain(env.0.providers.borrow().iter().filter(|e| &e.screen == screen).map(|e| e.provider.sheet()))
            .collect()
    }

    fn animate(&self, node: &str, capture: &mut StyleCapture) {
        if self.inner.services.borrow().animators.get(node).is_some_and(|a| a.unchanged_static(&capture.computed)) {
            return;
        }
        let Some(clock) = self.get_frame_clock() else { return };
        if !self.widget().is_none_or(|w| w.setting_boolean("gtk-enable-animations", true)) {
            let retired = {
                let mut s = self.services_mut();
                s.animators.values_mut().for_each(|a| a.stop_all());
                s.animation_tick.take()
            };
            drop(retired);
            return;
        }
        let Ok(now) = clock.get_frame_time() else { return };
        let mut animator = self.inner.services.borrow_mut().animators.remove(node).unwrap_or_default();
        let (shown, _) = animator.advance(capture.computed.clone(), now, &|name| capture.keyframe_styles(name));
        let (running, ticking) = {
            let mut s = self.services_mut();
            s.animators.insert(node.to_owned(), animator);
            let active = s.animators.iter_mut().fold(false, |acc, (name, a)| {
                acc | if name == node { a.running() } else { a.prune_settled(now) }
            });
            (active, s.animation_tick.is_some())
        };
        if running && !ticking {
            let weak = self.downgrade();
            let handler = clock.connect_phase(GdkFramePhase::Update, move |clock| {
                if let Some(c) = weak.upgrade() { c.handle_animation_tick(clock); }
            });
            let tick = StyleAnimationTick { clock, handler };
            let _ = tick.clock.begin_updating();
            self.services_mut().animation_tick = Some(tick);
        } else if !running && ticking {
            drop(self.services_mut().animation_tick.take());
        }
        capture.computed = shown;
    }

    fn handle_animation_tick(&self, clock: &GdkFrameClock) {
        let enabled = self.widget().is_none_or(|w| w.setting_boolean("gtk-enable-animations", true));
        let now = clock.get_frame_time().ok();
        let retired = {
            let mut s = self.services_mut();
            let active = if !enabled {
                s.animators.values_mut().for_each(|a| a.stop_all());
                false
            } else if let Some(now) = now {
                s.animators.values_mut().fold(false, |acc, a| acc | a.prune_settled(now))
            } else {
                false
            };
            (!active).then(|| s.animation_tick.take()).flatten()
        };
        drop(retired);
        self.invalidate();
    }

    pub(crate) fn set_frame_clock(&self, clock: Option<&GdkFrameClock>) {
        let same = match (self.get_frame_clock(), clock) {
            (Some(a), Some(b)) => a.same_object(b),
            (None, None) => true,
            _ => false,
        };
        if same { return; }
        let (retired, tick) = {
            let mut s = self.services_mut();
            (std::mem::replace(&mut s.clock, clock.cloned()), s.animation_tick.take())
        };
        drop((tick, retired));
    }

    pub(crate) fn retire_widget_frame_clock(&self) {
        let (retired, tick) = {
            let mut s = self.services_mut();
            (s.clock.take(), s.animation_tick.take())
        };
        drop((tick, retired));
    }

    pub(crate) fn set_style_registry(&self, registry: StylePropertyRegistry) {
        self.services_mut().registry = registry;
        self.invalidate();
    }

    pub(crate) fn legacy_cursor_colors(&self) -> Result<[Option<crate::gdk_values::GdkColor>; 2], ToolkitError> {
        Ok([None, None])
    }

    pub(crate) fn widget_style_property(&self, owner: &str, property: &StylePropertySpec) -> StyleValue {
        let css_name = format!("-{owner}-{}", property.name);
        self.provider_sheets()
            .iter()
            .any(|s| s.has_style_properties())
            .then(|| self.get_extra_style().ok())
            .flatten()
            .and_then(|extra| parse_css_style_property(extra.style_property_with_priority(&css_name)?.0, &property.default))
            .unwrap_or_else(|| property.default.clone())
    }

    pub(crate) fn get_style_property(&self, name: &str) -> Result<StyleValue, ToolkitError> {
        if let Some(widget) = self.widget() {
            if let Some((owner, spec)) = widget.style_class().style_property_owner(name) {
                return Ok(self.widget_style_property(&owner, &spec));
            }
        }
        self.inner.services.borrow().registry.lookup_property(name).map(|s| s.default).ok_or_else(|| unsupported_property(name))
    }

    pub(crate) fn lookup_color(&self, name: &str) -> Result<Option<ProfiledColor>, ToolkitError> {
        let sheets = self.provider_sheets();
        let borrowed: Vec<&CssStylesheet> = sheets.iter().map(Arc::as_ref).collect();
        let scope = CssColorScope::new(&borrowed);
        if let Some((_, expr)) = scope.lookup_with_priority(name) {
            return Ok(scope.evaluate(expr, self.get_color(self.get_state())?, &mut Vec::new()));
        }
        Ok(None)
    }

    pub(crate) fn get_extra_style(&self) -> Result<CssExtraStyle, ToolkitError> {
        let capture = self.capture()?;
        capture.extra_style_for_nodes(&capture.nodes)
    }

    pub fn set_settings(&self, settings: Option<&Settings>) {
        let unchanged = match (&self.inner.services.borrow().settings, settings) {
            (None, None) => true,
            (Some(b), Some(s)) => b.source.shares_settings_with(s),
            _ => false,
        };
        if unchanged { return; }
        let next = settings.map(|source| {
            let weak = self.downgrade();
            let handler = source.connect_changed(move |n| {
                if n.name == "gtk-font-name" {
                    if let Some(c) = weak.upgrade() { c.font_source_changed(); }
                }
            });
            StyleFontSettings { source: source.clone(), handler }
        });
        drop(std::mem::replace(&mut self.services_mut().settings, next));
        self.font_source_changed();
    }

    pub(crate) fn set_text_screen(&self, screen: Option<&GdkNativeScreen>) {
        let unchanged = match (&self.inner.services.borrow().text_screen, screen) {
            (None, None) => true,
            (Some(b), Some(s)) => b.source.identity() == s.identity(),
            _ => false,
        };
        if unchanged { return; }
        let next = screen.map(|source| {
            let weak = self.downgrade();
            let handler = source.connect_text_notify(move |_| {
                if let Some(c) = weak.upgrade() { c.font_source_changed(); }
            });
            StyleFontScreen { source: source.clone(), handler }
        });
        drop(std::mem::replace(&mut self.services_mut().text_screen, next));
        self.font_source_changed();
    }

    fn font_source_changed(&self) {
        if !self.inner.initializing_sources.get() { self.invalidate(); }
    }

    fn style_inputs(&self) -> Result<CssStyleInputs, ToolkitError> {
        Ok(CssStyleInputs { font: self.font_inputs()?, legacy_border_width: None })
    }

    fn font_inputs(&self) -> Result<CssFontInputs, ToolkitError> {
        let mut defaults = CssFontInputs::default();
        let (dpi, settings) = {
            let s = self.inner.services.borrow();
            (s.text_screen.as_ref().map(|b| b.source.get_resolution()), s.settings.as_ref().map(|b| b.source.clone()))
        };
        defaults.dpi = dpi.filter(|d| *d > 0.0);
        if let Some(settings) = settings {
            match settings.get("gtk-font-name")? {
                SettingValue::Text(Some(name)) => {
                    let known = self.inner.services.borrow().font_name.as_ref().filter(|(k, _)| *k == name).map(|(_, p)| p.clone());
                    let parsed = match known {
                        Some(p) => p,
                        None => {
                            let f = TextFontDescriptionValue::from_string(&name)?;
                            let p = StyleFontNameDefaults {
                                family: f.description.family.clone().filter(|_| f.is_set(TextAttributeKey::Family)),
                                size: (f.is_set(TextAttributeKey::Size) && f.description.size != 0)
                                    .then(|| (f64::from(f.description.size) / f64::from(TEXT_FONT_SCALE), f.description.absolute_size)),
                            };
                            self.services_mut().font_name = Some((name, p.clone()));
                            p
                        }
                    };
                    if let Some(family) = parsed.family { defaults.family = family; }
                    if let Some((size, abs)) = parsed.size { defaults.size = size; defaults.absolute_size = abs; }
                }
                SettingValue::Text(None) => {}
                _ => return Err(ToolkitError::new(ErrorDomain::Settings, ErrorKind::InvalidArgument, "settings: invalid value")),
            }
        }
        Ok(defaults)
    }

    pub(crate) fn get_font(&self, state: WidgetPathState) -> Result<Option<TextFontDescription>, ToolkitError> {
        self.font_description(state, false).map(|(f, _)| f)
    }

    pub(crate) fn get_font_for_render(&self, state: WidgetPathState) -> Result<Option<TextFontDescription>, ToolkitError> {
        self.font_description(state, true).map(|(f, _)| f)
    }

    pub(crate) fn font_and_capture(
        &self,
        state: WidgetPathState,
        absolute_size: bool,
    ) -> Result<(Option<TextFontDescription>, StyleCapture), ToolkitError> {
        self.font_description(state, absolute_size)
    }

    fn font_description(
        &self,
        state: WidgetPathState,
        absolute_size: bool,
    ) -> Result<(Option<TextFontDescription>, StyleCapture), ToolkitError> {
        let own = self.capture()?;
        let mut nodes = own.nodes.clone();
        if let Some(last) = nodes.last_mut() {
            last.set_state(state.css_state());
        }
        let mut font = TextFontDescription {
            family: own.style_inputs.first().map(|d| d.font.family.clone()),
            ..Default::default()
        };
        for index in 0..nodes.len() {
            let providers: Vec<_> = own.scopes[index].iter().map(Arc::as_ref).collect();
            let props = resolve_css_font_properties(&providers, &nodes[..=index], &font, &own.style_inputs[index].font, None)?;
            props.apply(&mut font);
        }
        let computed = own.computed_for_state_classes(state, &[], &[])?;
        let units = computed.font_size
            * f64::from(TEXT_FONT_SCALE)
            * if absolute_size { 1.0 } else { STYLE_FONT_POINTS_PER_INCH / computed.dpi };
        if !units.is_finite() || units < 0.0 {
            return Err(unsupported_property("font"));
        }
        font.size = units.round().clamp(0.0, f64::from(i32::MAX)) as i32;
        font.absolute_size = absolute_size;
        font.gravity = TextFontGravity::South;
        font.variations = None;
        font.features = None;
        Ok((Some(font), own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gdk_desktop::GdkDisplay;

    fn context_for(screen: &GdkScreen, env: &StyleEnvironment, name: &str, classes: &[&str]) -> (WidgetState, StyleContext) {
        let widget = WidgetState::new();
        let ctx = StyleContext::new(&widget, name, None, classes, CssState::default()).unwrap();
        ctx.set_screen(Some(screen), Some(env));
        (widget, ctx)
    }

    #[test]
    fn fallback_theme_defaults_apply_and_yield_to_higher_priorities() {
        let display = GdkDisplay::new(":99").unwrap();
        let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
        let env = StyleEnvironment::new();

        let (_w, window) = context_for(&screen, &env, "window", &[]);
        assert_eq!(window.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xed, 0xee, 0xf0, 0xff));
        assert_eq!(window.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x20, 0x23, 0x29, 0xff));

        let (_p, popup) = context_for(&screen, &env, "window", &["popup"]);
        assert_eq!(popup.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel().alpha, 0);

        let (_b, button) = context_for(&screen, &env, "button", &[]);
        assert_eq!(button.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), crate::theme::Theme::light().button_face().pixel());
        assert_eq!(button.get_background_color(WidgetPathState::PRELIGHT).unwrap().to_pixel(), RgbaPixel::new(0xd8, 0xe5, 0xf8, 0xff));
        assert_eq!(button.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), RgbaPixel::new(0x38, 0x69, 0xbb, 0xff));
        let pad = button.get_padding(WidgetPathState::NORMAL).unwrap();
        assert_eq!((pad.top, pad.right, pad.bottom, pad.left), (5, 9, 5, 9));

        let (_e, entry) = context_for(&screen, &env, "entry", &[]);
        assert_eq!(entry.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xff, 0xff, 0xff, 0xff));
        assert_eq!(entry.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), RgbaPixel::new(0x38, 0x69, 0xbb, 0xff));

        let (_t, textview) = context_for(&screen, &env, "textview", &[]);
        assert_eq!(textview.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xff, 0xff, 0xff, 0xff));

        let app = CssProvider::new();
        app.load_from_data("window { background-color: #112233; } button { background-color: #445566; }", STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
        assert_eq!(window.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x11, 0x22, 0x33, 0xff));
        assert_eq!(button.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x44, 0x55, 0x66, 0xff));
    }
}

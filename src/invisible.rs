//! Hidden InputOnly native root widget (`Invisible`).

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkNativeDisplay, GdkNativeScreen};
use crate::gdk_window::{GdkWindow, GdkWindowDisplay};
use crate::signal::{HandlerId, Signal};
use crate::widget::{WidgetClass, WidgetState};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::x11::{X11Request, X11WindowGeometry};
use crate::x11_worker::X11DetachedOperation;
use std::cell::RefCell;
use std::rc::Rc;

const INVISIBLE_NATIVE_POSITION: i16 = -100;
const INVISIBLE_NATIVE_EXTENT: u16 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvisibleErrorKind { Widget, Native, WrongScreen, Stale }

#[derive(Debug)]
pub struct InvisibleError {
    pub kind: InvisibleErrorKind,
    source: Option<Box<dyn std::error::Error>>,
}

impl InvisibleError {
    fn new(kind: InvisibleErrorKind) -> Self { Self { kind, source: None } }
    fn source_error(kind: InvisibleErrorKind, error: impl std::error::Error + 'static) -> Self {
        Self { kind, source: Some(Box::new(error)) }
    }
    fn native(error: impl std::error::Error + 'static) -> Self { Self::source_error(InvisibleErrorKind::Native, error) }
}

impl std::fmt::Display for InvisibleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "invisible widget: {:?}", self.kind) }
}
impl std::error::Error for InvisibleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { self.source.as_deref() }
}
impl From<ToolkitError> for InvisibleError {
    fn from(error: ToolkitError) -> Self {
        if error.domain() == ErrorDomain::Widget { Self::source_error(InvisibleErrorKind::Widget, error) } else { Self::native(error) }
    }
}

pub(crate) struct InvisibleScreenChange {
    #[allow(dead_code)]
    pub previous: GdkNativeScreen,
    #[allow(dead_code)]
    pub current: GdkNativeScreen,
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    display: GdkNativeDisplay,
    backend: GdkWindowDisplay,
    screen: RefCell<GdkNativeScreen>,
    changed: Signal<InvisibleScreenChange>,
    cleanup: RefCell<Option<X11DetachedOperation>>,
    failure: RefCell<Option<InvisibleError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(w) = self.widget.get_window() { let _ = w.destroy_queued(); }
    }
}

#[derive(Clone)]
pub struct Invisible(Rc<Inner>);

crate::impl_rc_handle!(Invisible => Inner);
pub(crate) type WeakInvisible = crate::handle::WeakHandle<Invisible>;

impl WeakInvisible {
    pub(crate) fn matches(&self, widget: &WidgetState) -> bool {
        self.upgrade().is_some_and(|o| o.widget().shares_state_with(widget))
    }
    pub(crate) fn matches_screen(&self, screen: Option<&GdkNativeScreen>) -> bool {
        self.upgrade().zip(screen).is_some_and(|(o, s)| same_screen(&o.get_screen(), s))
    }
}

struct InvisibleClass(WeakInvisible);

impl WidgetClass for InvisibleClass {
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        if !self.0.matches(widget) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"));
        }
        widget.realize_adopted_window()
    }
    fn destroy(&self, _widget: &WidgetState) {
        if let Some(owner) = self.0.upgrade() {
            if let Some(w) = owner.widget().get_window() { owner.retain_cleanup(&w); }
        }
    }
}

fn same_screen(a: &GdkNativeScreen, b: &GdkNativeScreen) -> bool {
    a.get_display() == b.get_display() && a.get_root_window() == b.get_root_window()
}

fn display_has_screen(display: &GdkNativeDisplay, screen: &GdkNativeScreen) -> bool {
    !display.is_closed()
        && display.identity() == screen.get_display()
        && (0..display.get_n_screens()).filter_map(|i| display.get_screen(i)).any(|c| same_screen(&c, screen))
}

impl Invisible {
    pub async fn new(display: &GdkNativeDisplay) -> Result<Self, InvisibleError> {
        Self::new_for_screen(display, &display.get_default_screen()).await
    }

    pub(crate) async fn new_for_screen(display: &GdkNativeDisplay, screen: &GdkNativeScreen) -> Result<Self, InvisibleError> {
        if !display_has_screen(display, screen) { return Err(InvisibleError::new(InvisibleErrorKind::WrongScreen)); }
        let backend = GdkWindowDisplay::from_native(display).map_err(InvisibleError::native)?;
        let types = crate::widget_path::WidgetPathTypes::new();
        let style_err = |e| InvisibleError::source_error(InvisibleErrorKind::Widget, e);
        let base = crate::widget::WidgetStyleClass::new(&types, "GtkWidget", "widget", None).map_err(style_err)?;
        let metadata = crate::widget::WidgetStyleClass::new(&types, "GtkInvisible", "widget", Some(&base)).map_err(style_err)?;
        let owner = Self(Rc::new_cyclic(|weak| Inner {
            widget: WidgetState::with_style_class(Rc::new(InvisibleClass(WeakInvisible::from_weak(weak.clone()))), metadata),
            display: display.clone(), backend, screen: RefCell::new(screen.clone()),
            changed: Signal::new(), cleanup: RefCell::new(None), failure: RefCell::new(None),
        }));
        let widget = owner.widget();
        widget.tag_invisible_root(WeakInvisible::from_weak(Rc::downgrade(&owner.0)))?;
        widget.set_has_window(true)?;
        widget.bind_native_screen(Some(screen))?;
        let weak = WeakInvisible::from_weak(Rc::downgrade(&owner.0));
        widget.set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))?;
        owner.realize().await?;
        Ok(owner)
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub(crate) fn get_screen(&self) -> GdkNativeScreen { self.0.screen.borrow().clone() }
    pub fn take_error(&self) -> Option<InvisibleError> { self.0.failure.borrow_mut().take() }
    pub fn disconnect(&self, handler: HandlerId) -> bool { self.0.changed.disconnect(handler) }

    pub async fn realize(&self) -> Result<GdkWindow, InvisibleError> {
        let widget = self.widget();
        widget.ensure_live()?;
        if widget.get_realized() {
            return widget.get_window().filter(|w| !w.is_destroyed()).ok_or_else(|| InvisibleError::new(InvisibleErrorKind::Stale));
        }
        let screen = self.get_screen();
        let parent = match widget.get_parent_window()? {
            Some(parent) => {
                if parent.get_display() != screen.get_display() { return Err(InvisibleError::new(InvisibleErrorKind::WrongScreen)); }
                let geom = parent.get_geometry().await.map_err(InvisibleError::native)?;
                if geom.native.root != screen.get_root_window() { return Err(InvisibleError::new(InvisibleErrorKind::WrongScreen)); }
                geom.native.window
            }
            None => screen.get_root_window(),
        };
        let geom = X11WindowGeometry { x: INVISIBLE_NATIVE_POSITION, y: INVISIBLE_NATIVE_POSITION, width: INVISIBLE_NATIVE_EXTENT, height: INVISIBLE_NATIVE_EXTENT };
        let window = self.0.backend.create_input_only_with_events(parent, geom, widget.get_events(), crate::scaling::ScaleFactor::default())
            .await.map_err(InvisibleError::native)?;
        let admission = (|| -> Result<(), InvisibleError> {
            if widget.is_destroyed() || widget.get_realized() || !same_screen(&self.get_screen(), &screen) {
                return Err(InvisibleError::new(InvisibleErrorKind::Stale));
            }
            widget.set_window(Some(window.clone()))?;
            widget.register_window(window.clone())?;
            widget.realize()?;
            Ok(())
        })();
        if let Err(err) = admission { self.retain_cleanup(&window); return Err(err); }
        Ok(window)
    }

    pub async fn set_screen(&self, screen: &GdkNativeScreen) -> Result<Option<X11Request>, InvisibleError> {
        self.widget().ensure_live()?;
        let previous = self.get_screen();
        if same_screen(&previous, screen) { return Ok(None); }
        if !display_has_screen(&self.0.display, screen) { return Err(InvisibleError::new(InvisibleErrorKind::WrongScreen)); }
        let realized = self.widget().get_realized();
        let request = if realized { self.widget().unrealize().await? } else { None };
        self.0.screen.replace(screen.clone());
        self.widget().bind_native_screen(Some(screen))?;
        self.widget().propagate_screen_changed(Some(previous.clone()))?;
        self.widget().notify_property("screen");
        self.0.changed.emit(&InvisibleScreenChange { previous, current: screen.clone() });
        if realized { self.realize().await?; }
        Ok(request)
    }

    pub async fn show(&self) -> Result<Option<X11Request>, InvisibleError> {
        if !self.widget().get_realized() { self.realize().await?; }
        self.widget().set_visible(true)?;
        Ok(self.widget().map().await?)
    }

    pub async fn hide(&self) -> Result<Option<X11Request>, InvisibleError> {
        let request = self.widget().unmap().await?;
        self.widget().set_visible(false)?;
        Ok(request)
    }

    pub async fn destroy(&self) -> Result<Option<X11Request>, InvisibleError> {
        self.widget().destroy();
        match self.0.cleanup.borrow_mut().take() {
            Some(op) => match op.await.map_err(InvisibleError::native)? {
                crate::x11_worker::X11OperationResult::Destroyed(req) => Ok(Some(req)),
                _ => Err(InvisibleError::new(InvisibleErrorKind::Native)),
            },
            None => self.take_error().map_or(Ok(None), Err),
        }
    }

    fn retain_cleanup(&self, window: &GdkWindow) {
        match window.destroy_queued() {
            Ok(Some(op)) => *self.0.cleanup.borrow_mut() = Some(op),
            Ok(None) => {}
            Err(err) => *self.0.failure.borrow_mut() = Some(InvisibleError::native(err)),
        }
    }
}

impl WidgetObject for Invisible { fn widget_state(&self) -> WidgetState { self.widget() } }

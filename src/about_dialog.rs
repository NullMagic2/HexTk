//! About dialog owning metadata, concrete dialog pages, credits grid, and URI link activation.

mod appearance;
use crate::box_layout::BoxOrientation;
use crate::geometry::PixelDimensions;
use crate::separator::Separator;
use crate::dialog::{Dialog, ResponseId};
use crate::dialog_actions::{
    DEFAULT_DIALOG_BUTTON_HEIGHT, DEFAULT_DIALOG_BUTTON_WIDTH, DialogAction, DialogActionRole,
    DialogActions,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_program::GdkProgram;
use crate::grid::{Grid, GridAttachment};
use crate::icon_set::IconSize;
use crate::icon_theme::IconTheme;
use crate::image::{Image, ImagePixels};
use crate::link_button::LinkButton;
use crate::localization::{GTK_COMPAT_TRANSLATION_DOMAIN, TranslationContext};
use crate::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use crate::signal::{HandledSignal, HandlerId};
use crate::stack::{Stack, StackChildId, WeakStack};
use crate::stack_switcher::StackSwitcher;
use crate::widget::{Button, Label, LabelJustification, WidgetChange, WidgetError, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use crate::window_group::WindowEnvironment;
use std::cell::{Cell, Ref, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

const CONTENT_SPACING: i16 = 12;
const CREDITS_ROW_SPACING: u32 = 2;
const CREDITS_COL_SPACING: u32 = 8;
const CREDITS_PAGE_SPACING: i16 = 8;
const CREDITS_BORDER: i16 = 5;
const SMALL_OPEN: &str = "<span size=\"small\">";
const SMALL_CLOSE: &str = "</span>";
const LICENSE_MAX_WIDTH_CHARS: i32 = 60;
const TITLE_FMT: &str = "About %s";
const LINK_ERROR_TEXT: &str = "Could not show link";
const LICENSE_PREAMBLE: &str = "This program comes with absolutely no warranty.\nSee the <a href=\"%s\">%s</a> for details.";
const LOGO_SIZE_STEPS: [i32; 4] = [48, 64, 96, 128];
const SCALABLE_ICON_SIZE: i32 = -1;
const MAX_FORMAT_NUMBER: usize = 65_536;
const MAIN_PAGE: &str = "main";
const CREDITS_PAGE: &str = "credits";
const LICENSE_PAGE: &str = "license";
const TEMPLATE_LOGO_ICON: &str = "image-missing";

fn dlg_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Dialog, kind, msg)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AboutLicense {
    #[default]
    Unknown, Custom, Gpl20OrLater, Gpl30OrLater, Lgpl21OrLater, Lgpl30OrLater, Bsd2Clause, Mit,
    Artistic20, Gpl20Only, Gpl30Only, Lgpl21Only, Lgpl30Only, Agpl30OrLater, Agpl30Only,
    Bsd3Clause, Apache20, Mpl20,
}

impl AboutLicense {
    pub fn name(self) -> &'static str { self.details().0 }
    pub fn url(self) -> Option<&'static str> { self.details().1 }

    fn details(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Unknown => ("License", None),
            Self::Custom => ("Custom License", None),
            Self::Gpl20OrLater => ("GNU General Public License, version 2 or later", Some("https://www.gnu.org/licenses/old-licenses/gpl-2.0.html")),
            Self::Gpl30OrLater => ("GNU General Public License, version 3 or later", Some("https://www.gnu.org/licenses/gpl-3.0.html")),
            Self::Lgpl21OrLater => ("GNU Lesser General Public License, version 2.1 or later", Some("https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html")),
            Self::Lgpl30OrLater => ("GNU Lesser General Public License, version 3 or later", Some("https://www.gnu.org/licenses/lgpl-3.0.html")),
            Self::Bsd2Clause => ("BSD 2-Clause License", Some("https://opensource.org/licenses/bsd-license.php")),
            Self::Mit => ("The MIT License (MIT)", Some("https://opensource.org/licenses/mit-license.php")),
            Self::Artistic20 => ("Artistic License 2.0", Some("https://opensource.org/licenses/artistic-license-2.0.php")),
            Self::Gpl20Only => ("GNU General Public License, version 2 only", Some("https://www.gnu.org/licenses/old-licenses/gpl-2.0.html")),
            Self::Gpl30Only => ("GNU General Public License, version 3 only", Some("https://www.gnu.org/licenses/gpl-3.0.html")),
            Self::Lgpl21Only => ("GNU Lesser General Public License, version 2.1 only", Some("https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html")),
            Self::Lgpl30Only => ("GNU Lesser General Public License, version 3 only", Some("https://www.gnu.org/licenses/lgpl-3.0.html")),
            Self::Agpl30OrLater => ("GNU Affero General Public License, version 3 or later", Some("https://www.gnu.org/licenses/agpl-3.0.html")),
            Self::Agpl30Only => ("GNU Affero General Public License, version 3 only", Some("https://www.gnu.org/licenses/agpl-3.0.html")),
            Self::Bsd3Clause => ("BSD 3-Clause License", Some("https://opensource.org/licenses/BSD-3-Clause")),
            Self::Apache20 => ("Apache License, Version 2.0", Some("https://opensource.org/licenses/Apache-2.0")),
            Self::Mpl20 => ("Mozilla Public License 2.0", Some("https://opensource.org/licenses/MPL-2.0")),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum AboutLogo {
    #[default]
    Empty,
    Cleared,
    Pixels(Arc<ImagePixels>),
    IconName(Arc<str>),
    DefaultIcons(Vec<Arc<ImagePixels>>),
}

#[derive(Clone, Debug, Default)]
pub struct AboutDefaults {
    pub program_name: Option<Arc<str>>,
    pub logo: Option<Arc<ImagePixels>>,
    pub program: Option<GdkProgram>,
}

type People = Option<Arc<[Arc<str>]>>;

#[derive(Clone, Debug)]
struct CreditSection {
    name: Arc<str>,
    people: Arc<[Arc<str>]>,
}

#[derive(Clone, Debug, Default)]
struct Metadata {
    program_name: Option<Arc<str>>,
    version: Option<Arc<str>>,
    copyright: Option<Arc<str>>,
    comments: Option<Arc<str>>,
    license: Option<Arc<str>>,
    license_type: AboutLicense,
    wrap_license: bool,
    website: Option<Arc<str>>,
    website_label: Option<Arc<str>>,
    translator_credits: Option<Arc<str>>,
    authors: People,
    documenters: People,
    artists: People,
    credit_sections: Vec<CreditSection>,
    logo: AboutLogo,
}

impl Metadata {
    fn translators(&self) -> People {
        let credits = self.translator_credits.as_deref()?;
        if matches!(credits, "translator_credits" | "translator-credits") { return None; }
        Some(credits.split('\n').map(Arc::from).collect())
    }

    fn has_credits(&self) -> bool {
        self.authors.is_some() || self.documenters.is_some() || self.artists.is_some()
            || !self.credit_sections.is_empty() || self.translators().is_some()
    }

    fn has_custom_license(&self) -> bool {
        self.license_type == AboutLicense::Custom && self.license.as_deref().is_some_and(|v| !v.is_empty())
    }
}

/// The shared page model is preserved across both presentations.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AboutDialogStyle {
    /// Folder tabs and a leading text column beside the application artwork.
    #[default]
    Tabs,
    /// Linked buttons and a centered application icon.
    Buttons,
}

#[derive(Clone)]
pub struct AboutContent {
    pub root: WidgetBox,
    pub stack: Stack,
    pub switcher: StackSwitcher,
    pub logo: Image,
    pub name_label: Label,
    pub version_label: Label,
    pub license_label: Label,
    pub license_page: Option<Label>,
    pub links: Vec<LinkButton>,
    pub credits_grid: Grid,
    pub close_button: Button,
}

struct CreditsPage {
    root: WidgetBox,
    grid: Grid,
    initialized: Cell<bool>,
    attached: RefCell<Option<(WeakStack, StackChildId)>>,
}

#[doc(hidden)]
pub struct Inner {
    window: Window,
    dialog: Dialog,
    defaults: AboutDefaults,
    metadata: RefCell<Metadata>,
    style: Cell<AboutDialogStyle>,
    content: RefCell<Option<Rc<AboutContent>>>,
    credits_page: RefCell<Option<Rc<CreditsPage>>>,
    translations: TranslationContext,
    activate_link: HandledSignal<Arc<str>>,
    base_handler: Cell<Option<HandlerId>>,
    icon_theme: RefCell<Option<(IconTheme, HandlerId)>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.window.widget().disconnect_changed(h); }
        self.dialog.destroy();
        if let Some((theme, h)) = self.icon_theme.get_mut().take() { theme.disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct AboutDialog {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(AboutDialog => Inner, inner);
pub type WeakAboutDialog = crate::handle::WeakHandle<AboutDialog>;

impl WidgetObject for AboutDialog {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.inner.window.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.inner.window.forall_children() }
}

macro_rules! about_text_props {
    ($($get:ident, $set:ident => $field:ident, $prop:literal;)*) => {$(
        pub fn $get(&self) -> Option<Arc<str>> { self.metadata().$field.clone() }
        pub fn $set(&self, value: Option<&str>) -> Result<(), ToolkitError> {
            if self.metadata().$field.as_deref() == value { return Ok(()); }
            self.edit(&[$prop], |s| s.$field = value.map(Arc::from))
        }
    )*};
}

macro_rules! about_people_props {
    ($($get:ident, $set:ident => $field:ident, $prop:literal;)*) => {$(
        pub fn $get(&self) -> People { self.metadata().$field.clone() }
        pub fn $set(&self, people: Option<&[&str]>) -> Result<(), ToolkitError> {
            let owned = people.map(|p| p.iter().copied().map(Arc::from).collect());
            if self.metadata().$field == owned { return Ok(()); }
            self.edit(&[$prop], |s| s.$field = owned)
        }
    )*};
}

impl AboutDialog {
    pub fn new() -> Result<Self, ToolkitError> { Self::new_with_defaults(AboutDefaults::default()) }
    pub fn new_with_defaults(defaults: AboutDefaults) -> Result<Self, ToolkitError> { Self::new_with_services(defaults, None) }
    pub fn new_with_services(defaults: AboutDefaults, theme: Option<&IconTheme>) -> Result<Self, ToolkitError> {
        Self::with_window(defaults, theme, Window::new())
    }
    pub fn new_with_environment(defaults: AboutDefaults, theme: Option<&IconTheme>, env: &WindowEnvironment) -> Result<Self, ToolkitError> {
        Self::with_window(defaults, theme, Window::with_environment(env)?)
    }

    fn with_window(mut defaults: AboutDefaults, theme: Option<&IconTheme>, window: Window) -> Result<Self, ToolkitError> {
        if defaults.program.is_none() && defaults.program_name.is_none() {
            defaults.program = Some(GdkProgram::from_process()?);
        }
        window.widget().set_constructed_type("GtkAboutDialog", "window");
        window.request_initial_hints(Some(crate::gdk_window::GdkWindowTypeHint::Dialog), Some(true));
        window.install_default_csd_titlebar()?;
        let dialog = Dialog::new();
        let close = DialogAction::new(DialogActionRole::Close, ResponseId::DELETE_EVENT, "Close", DEFAULT_DIALOG_BUTTON_WIDTH, DEFAULT_DIALOG_BUTTON_HEIGHT)?;
        let mut actions = DialogActions::new(vec![close])?;
        actions.set_default_response(Some(ResponseId::DELETE_EVENT))?;
        dialog.set_actions(actions)?;
        let metadata = Metadata {
            program_name: default_program_name(&defaults),
            logo: defaults.logo.clone().map(AboutLogo::Pixels).or_else(|| default_icon_logo(&window)).unwrap_or_default(),
            ..Metadata::default()
        };
        let about = Self {
            inner: Rc::new(Inner {
                window, dialog, defaults, style: Cell::default(), metadata: RefCell::new(metadata),
                content: RefCell::new(None), credits_page: RefCell::new(None),
                translations: TranslationContext::new(), activate_link: HandledSignal::new(),
                base_handler: Cell::new(None), icon_theme: RefCell::new(None),
            }),
        };
        let weak = about.downgrade();
        let handler = about.widget().connect_changed(move |change| {
            if let (WidgetChange::Destroyed, Some(about)) = (change, weak.upgrade()) {
                about.inner.dialog.destroy();
                about.inner.content.take();
                about.inner.activate_link.disconnect_all();
            }
        })?;
        about.inner.base_handler.set(Some(handler));
        match theme {
            Some(t) => about.set_icon_theme(Some(t))?,
            None => about.synchronize_content()?,
        }
        Ok(about)
    }

    pub fn widget(&self) -> WidgetState { self.inner.window.widget() }
    pub fn window(&self) -> Window { self.inner.window.clone() }
    pub fn dialog(&self) -> Dialog { self.inner.dialog.clone() }
    pub fn downgrade(&self) -> WeakAboutDialog { crate::handle::RcHandle::downgrade(self) }
    pub fn content(&self) -> Option<Rc<AboutContent>> { self.inner.content.borrow().clone() }
    pub fn style(&self) -> AboutDialogStyle { self.inner.style.get() }

    pub fn set_style(&self, style: AboutDialogStyle) -> Result<(), ToolkitError> {
        if self.style() == style { return Ok(()); }
        self.inner.style.set(style);
        self.synchronize_content()
    }

    pub fn application_program(&self) -> Option<GdkProgram> { self.inner.defaults.program.clone() }
    pub fn credit_translations(&self) -> TranslationContext { self.inner.translations.clone() }
    pub fn credits_initialized(&self) -> bool {
        self.inner.credits_page.borrow().as_ref().is_some_and(|p| p.initialized.get())
    }

    pub fn set_icon_theme(&self, theme: Option<&IconTheme>) -> Result<(), ToolkitError> {
        let next = theme.map(|theme| {
            let weak = self.downgrade();
            let h = theme.connect_changed(move |_| { if let Some(a) = weak.upgrade() { let _ = a.synchronize_content(); } });
            (theme.clone(), h)
        });
        if let Some((retired, h)) = self.inner.icon_theme.replace(next) { retired.disconnect_changed(h); }
        self.synchronize_content()
    }

    crate::signal_methods! {
        pub connect_ret connect_activate_link(&Arc<str>, bool) => [inner.activate_link];
        pub disconnect disconnect_activate_link => [inner.activate_link];
    }

    pub fn activate_link(&self, uri: &str) -> bool {
        if self.widget().is_destroyed() { return false; }
        let uri = Arc::<str>::from(uri);
        if self.inner.activate_link.emit_handled(&uri).is_none() { self.activate_link_default(&uri); }
        true
    }

    pub(crate) fn activate_link_default(&self, uri: &str) {
        let launch = match crate::uri_launcher::show_uri_on_window(Some(&self.inner.window), uri, crate::gdk_desktop::GDK_CURRENT_TIME) {
            Ok(l) => l,
            Err(e) => return self.show_link_error(&ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("about link: launch: {:?}", e))),
        };
        let window = &self.inner.window;
        let ctx = window.widget_work_context().or_else(|| window.environment().native_services().map(|s| s.events.context()));
        let Some(ctx) = ctx else { return self.show_link_error(&dlg_err(ErrorKind::Unavailable, "about link: missing context")); };
        ctx.spawn_local(async move { let _ = launch.await; });
    }

    fn show_link_error(&self, cause: &ToolkitError) { let _ = self.present_link_error(cause); }

    fn present_link_error(&self, cause: &ToolkitError) -> Result<(), ToolkitError> {
        use crate::dialog::{MessageButtons, MessageDialog, MessageType};
        let text = self.translate(LINK_ERROR_TEXT)?;
        let render = |e: ToolkitError| ToolkitError::message(ErrorDomain::Dialog, ErrorKind::Render, e.to_string());
        let msg = MessageDialog::new(Some(&self.inner.window), MessageType::Error, MessageButtons::Close, &text).map_err(render)?;
        msg.format_secondary_text(Some(&cause.to_string())).map_err(render)?;
        let d = msg.dialog();
        d.window().set_destroy_with_parent(true);
        d.connect_response(|(d, _)| d.window().widget().destroy());
        d.window().widget().set_visible(true)?;
        d.window().get_group().add_grab(&OwnedWidget::new(msg)).map(drop).map_err(|e| ToolkitError::from_debug(ErrorDomain::Dialog, ErrorKind::Render, e))
    }

    fn metadata(&self) -> Ref<'_, Metadata> { self.inner.metadata.borrow() }

    fn edit(&self, props: &[&'static str], change: impl FnOnce(&mut Metadata)) -> Result<(), ToolkitError> {
        change(&mut self.inner.metadata.borrow_mut());
        if props.iter().any(|p| matches!(*p, "authors" | "documenters" | "artists" | "translator-credits" | "credit-sections")) {
            self.inner.credits_page.take();
        }
        let rebuilt = self.synchronize_content();
        for p in props { self.widget().notify_property(p); }
        rebuilt
    }

    pub fn get_program_name(&self) -> Option<Arc<str>> { self.metadata().program_name.clone() }
    pub fn set_program_name(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        let value = value.map(Arc::from).or_else(|| default_program_name(&self.inner.defaults));
        if self.metadata().program_name == value { return Ok(()); }
        self.edit(&["program-name"], |s| s.program_name = value)
    }

    about_text_props! {
        get_version, set_version => version, "version";
        get_copyright, set_copyright => copyright, "copyright";
        get_comments, set_comments => comments, "comments";
        get_website, set_website => website, "website";
        get_website_label, set_website_label => website_label, "website-label";
        get_translator_credits, set_translator_credits => translator_credits, "translator-credits";
    }

    about_people_props! {
        get_authors, set_authors => authors, "authors";
        get_documenters, set_documenters => documenters, "documenters";
        get_artists, set_artists => artists, "artists";
    }

    pub fn get_license(&self) -> Option<Arc<str>> { self.metadata().license.clone() }
    pub fn set_license(&self, license: Option<&str>) -> Result<(), ToolkitError> {
        if self.get_license().as_deref() == license && matches!(self.get_license_type(), AboutLicense::Custom | AboutLicense::Unknown) { return Ok(()); }
        self.edit(&["license", "license-type"], |s| {
            s.license_type = if license.is_some() { AboutLicense::Custom } else { AboutLicense::Unknown };
            s.license = license.map(Arc::from);
        })
    }

    pub fn get_logo(&self) -> Option<Arc<ImagePixels>> {
        if self.widget().is_destroyed() { return None; }
        match &self.metadata().logo { AboutLogo::Pixels(p) => Some(p.clone()), _ => None }
    }

    pub fn get_logo_icon_name(&self) -> Option<Arc<str>> {
        if self.widget().is_destroyed() { return None; }
        match &self.metadata().logo {
            AboutLogo::IconName(n) => Some(n.clone()),
            AboutLogo::Empty => Some(Arc::from(TEMPLATE_LOGO_ICON)),
            _ => None,
        }
    }

    pub fn set_logo(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        let logo = pixels.map(AboutLogo::Pixels)
            .or_else(|| default_icon_logo(&self.inner.window).or_else(|| self.inner.defaults.logo.clone().map(AboutLogo::Pixels)));
        let mut props = vec!["logo"];
        if self.get_logo_icon_name().is_some() { props.push("logo-icon-name"); }
        self.edit(&props, |s| if let Some(l) = logo { s.logo = l; })
    }

    pub fn set_logo_icon_name(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        let logo = name.map_or(AboutLogo::Cleared, |n| AboutLogo::IconName(Arc::from(n)));
        let mut props = vec!["logo-icon-name"];
        if self.get_logo().is_some() { props.push("logo"); }
        self.edit(&props, |s| s.logo = logo)
    }

    pub fn get_license_type(&self) -> AboutLicense { self.metadata().license_type }
    pub fn get_wrap_license(&self) -> bool { self.metadata().wrap_license }

    pub fn set_wrap_license(&self, wrap: bool) -> Result<(), ToolkitError> {
        if self.get_wrap_license() == wrap { return Ok(()); }
        self.edit(&["wrap-license"], |s| s.wrap_license = wrap)
    }

    pub fn set_license_type(&self, license: AboutLicense) -> Result<(), ToolkitError> {
        if self.get_license_type() == license { return Ok(()); }
        if license == AboutLicense::Custom { return self.edit(&["license-type"], |s| s.license_type = license); }
        let name = self.translate(license.name())?;
        let fmt = self.translate(LICENSE_PREAMBLE)?;
        let url = license.url().map(Arc::from).or_else(|| self.get_website()).unwrap_or_else(|| Arc::from("(null)"));
        let preamble = format_about_translation(&fmt, &[url.as_ref(), name.as_str()])?;
        self.edit(&["license-type", "license", "wrap-license"], |s| {
            s.license_type = license;
            s.license = Some(Arc::from(preamble));
            s.wrap_license = true;
        })
    }

    pub fn add_credit_section(&self, name: &str, people: &[&str]) -> Result<(), ToolkitError> {
        let sec = CreditSection { name: Arc::from(name), people: people.iter().copied().map(Arc::from).collect() };
        self.edit(&["credit-sections"], |s| s.credit_sections.push(sec))
    }

    fn translate(&self, message: &str) -> Result<String, ToolkitError> {
        Ok(self.inner.translations.translate(Some(GTK_COMPAT_TRANSLATION_DOMAIN), message)?)
    }

    pub fn synchronize_content(&self) -> Result<(), ToolkitError> {
        let metadata = self.metadata().clone();
        let program = metadata.program_name.as_deref().unwrap_or("(null)");
        let title = format_about_translation(&self.translate(TITLE_FMT)?, &[program])?;
        self.inner.window.set_title(Some(&title))?;
        let content = Rc::new(self.build_content(&metadata)?);
        self.inner.window.set_child(Some(&OwnedWidget::new(content.root.clone())))?;
        self.inner.content.replace(Some(content.clone()));
        if content.stack.visible_child_name().as_deref() == Some(CREDITS_PAGE) {
            self.populate_credits_once()?;
        }
        Ok(())
    }

    fn build_content(&self, m: &Metadata) -> Result<AboutContent, ToolkitError> {
        let tabs = self.style() == AboutDialogStyle::Tabs;
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        root.widget().set_margins(WidgetMargins { left: 16, right: 16, top: 16, bottom: 16 });
        let stack = Stack::embedded();
        stack.widget().get_style_context()?.add_class("about-pages")?;
        let switcher = StackSwitcher::with_button_setup(Some(if tabs { appearance::tab } else { appearance::segment }))?;
        let main = WidgetBox::new(BoxOrientation::Vertical, CONTENT_SPACING);
        let text = WidgetBox::new(BoxOrientation::Vertical, 4);
        let logo = self.build_logo(&m.logo)?;
        let has_logo = !matches!(m.logo, AboutLogo::Empty | AboutLogo::Cleared);
        let align = if tabs { WidgetAlignment::Start } else { WidgetAlignment::Center };
        let x = if tabs { 0.0 } else { 0.5 };
        if tabs {
            main.widget().set_margins(WidgetMargins { left: 20, right: 20, top: 16, bottom: 14 });
            let row = WidgetBox::new(BoxOrientation::Horizontal, 12);
            row.pack_start(OwnedWidget::new(text.clone()), true, true, 0)?;
            if has_logo { pack(&row, OwnedWidget::new(logo.clone()))?; }
            row.widget().set_visible(true)?;
            main.pack_start(OwnedWidget::new(row), true, true, 0)?;
        } else {
            if has_logo { pack(&main, OwnedWidget::new(logo.clone()))?; }
            pack(&main, OwnedWidget::new(text.clone()))?;
        }
        text.widget().set_visible(true)?;
        text.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let name_label = Label::new("");
        let program = m.program_name.as_deref().unwrap_or("");
        name_label.set_markup(format!("<span size='x-large' weight='bold'>{}</span>", crate::text_markup::escape_text(program)))?;
        let version_label = Label::new("");
        if let Some(v) = m.version.as_deref() { allow_invalid_markup(version_label.set_markup(v))?; }
        for label in [&name_label, &version_label] {
            label.set_xalign(x);
            label.set_selectable(true)?;
            pack(&text, OwnedWidget::new(label.clone()))?;
        }
        version_label.widget().set_no_show_all(true)?;
        version_label.widget().set_visible(m.version.is_some())?;
        if let Some(comment) = &m.comments {
            let label = pack_label(&text, comment, x)?;
            label.widget().set_margin_top(8);
        }
        let mut links = Vec::new();
        if let Some(uri) = m.website.as_deref() {
            let link = self.pack_link(&text, uri, m.website_label.as_deref().unwrap_or("Website"))?;
            link.widget().set_alignment(WidgetLayoutAxis::Horizontal, align);
            links.push(link);
        } else if let Some(label) = m.website_label.as_deref() {
            pack_label(&text, label, x)?;
        }
        if let Some(copyright) = &m.copyright {
            if tabs { pack(&main, OwnedWidget::new(Separator::new(BoxOrientation::Horizontal)))?; }
            pack_label(&main, copyright, x)?;
        }
        let license_label = Label::new("license");
        license_label.set_use_markup(true)?;
        license_label.set_justify(LabelJustification::Center)?;
        license_label.set_line_wrap(true)?;
        license_label.set_selectable(true)?;
        license_label.widget().set_no_show_all(true)?;
        license_label.set_max_width_chars(LICENSE_MAX_WIDTH_CHARS);
        let license_visible = m.license_type != AboutLicense::Custom && m.license.is_some();
        if license_visible {
            let lic = m.license.as_deref().unwrap_or("");
            allow_invalid_markup(license_label.set_markup(format!("{SMALL_OPEN}{lic}{SMALL_CLOSE}")))?;
        }
        license_label.connect_activate_link(self.link_forwarder());
        main.pack_start(OwnedWidget::new(license_label.clone()), false, false, 0)?;
        license_label.widget().set_visible(license_visible)?;
        main.widget().set_visible(true)?;
        stack.add_titled(OwnedWidget::new(main), MAIN_PAGE.to_owned(), self.translate("About")?)?;

        let selected = self.content().and_then(|c| c.stack.visible_child_name());
        let credits = self.credits_page()?;
        if let Some((owner, id)) = credits.attached.take()
            && let Some(owner) = owner.upgrade() { owner.remove(id)?; }
        credits.root.widget().set_visible(m.has_credits())?;
        let id = stack.add_titled(OwnedWidget::new(credits.root.clone()), CREDITS_PAGE.to_owned(), self.translate("Credits")?)?;
        credits.attached.replace(Some((stack.downgrade(), id)));
        let license_page = if m.has_custom_license() {
            let label = Label::new(m.license.as_deref().unwrap_or("").to_owned());
            label.set_line_wrap(m.wrap_license)?;
            label.set_selectable(true)?;
            label.widget().set_visible(true)?;
            label.set_xalign(0.0);
            label.set_yalign(0.0);
            let scroll = ScrolledWindow::new()?;
            scroll.set_policies(ScrolledWindowPolicies {
                horizontal: if m.wrap_license { ScrolledWindowPolicy::Never } else { ScrolledWindowPolicy::Automatic },
                vertical: ScrolledWindowPolicy::Automatic,
            })?;
            scroll.set_child(Some(OwnedWidget::new(label.clone())))?;
            if let Some(vp) = scroll.viewport() { vp.widget().get_style_context()?.add_class("about-pages")?; }
            scroll.widget().set_margins(WidgetMargins { left: 18, right: 18, top: 14, bottom: 14 });
            scroll.widget().set_visible(true)?;
            stack.add_titled(OwnedWidget::new(scroll), LICENSE_PAGE.to_owned(), self.translate("License")?)?;
            Some(label)
        } else { None };
        // Keep application-defined sections when changing the presentation or metadata.
        if let Some(old) = self.content() {
            for page in old.stack.snapshot().children {
                if let (Some(name), Some(title)) = (page.name, page.title)
                    && !matches!(name.as_str(), MAIN_PAGE | CREDITS_PAGE | LICENSE_PAGE)
                {
                    old.stack.remove(page.id)?;
                    stack.add_titled(page.object, name, title)?;
                }
            }
        }
        if let Some(sel) = selected.filter(|n| stack.child_by_name(n).is_some_and(|c| c.public_visible)) { stack.set_visible_child_name(&sel)?; }
        switcher.set_stack(Some(&stack))?;
        switcher.widget().set_no_show_all(true)?;
        switcher.widget().set_visible(stack.snapshot().children.iter().filter(|p| p.public_visible).count() > 1)?;
        switcher.widget().set_alignment(WidgetLayoutAxis::Horizontal, align);
        if tabs {
            switcher.widget().set_margin_start(crate::notebook::tab::START_INSET as i16);
            appearance::install_card(&root, &stack, &switcher)?;
        } else {
            switcher.widget().set_margin_bottom(14);
        }
        let (weak, obs, nav) = (self.downgrade(), stack.downgrade(), switcher.downgrade());
        stack.connect_changed(move |kind| {
            use crate::stack::StackChangeKind::*;
            let Some(s) = obs.upgrade() else { return; };
            if matches!(kind, Children | ChildVisibility | ChildMetadata) && let Some(nav) = nav.upgrade() {
                let _ = nav.widget().set_visible(s.snapshot().children.iter().filter(|p| p.public_visible).count() > 1);
            }
            if *kind == Selection && s.visible_child_name().as_deref() == Some(CREDITS_PAGE)
                && let Some(a) = weak.upgrade() { let _ = a.populate_credits_once(); }
        });
        root.pack_start(OwnedWidget::new(switcher.clone()), false, true, 0)?;
        stack.widget().set_visible(true)?;
        stack.widget().set_size_request(if tabs { 438 } else { 344 }, if tabs { 178 } else { 250 });
        root.pack_start(OwnedWidget::new(stack.clone()), true, true, 0)?;

        let close_button = Button::new("Close");
        let weak = self.downgrade();
        close_button.connect_clicked(move |_| { if let Some(a) = weak.upgrade() { a.close(); } })?;
        close_button.widget().set_visible(true)?;
        close_button.widget().set_size_request(112, 36);
        close_button.widget().set_margin_top(20);
        close_button.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        root.pack_end(OwnedWidget::new(close_button.clone()), false, true, 0)?;
        root.widget().set_visible(true)?;
        Ok(AboutContent {
            root, stack, switcher, logo, name_label, version_label, license_label,
            license_page, links, credits_grid: credits.grid.clone(), close_button,
        })
    }

    fn close(&self) {
        let _ = self.inner.dialog.respond(ResponseId::DELETE_EVENT);
        if let Some(c) = self.content() { let _ = c.stack.set_visible_child_name(MAIN_PAGE); }
        let _ = self.widget().set_visible(false);
    }

    fn build_logo(&self, logo: &AboutLogo) -> Result<Image, ToolkitError> {
        let theme = self.inner.icon_theme.borrow().as_ref().map(|(t, _)| t.clone());
        let name = match logo {
            AboutLogo::Empty => {
                return Ok(match theme {
                    Some(t) => Image::new_from_icon_name(Some(TEMPLATE_LOGO_ICON), IconSize::DIALOG, Rc::new(t))?,
                    None => Image::new_from_named_resource(TEMPLATE_LOGO_ICON, IconSize::DIALOG, None)?,
                });
            }
            AboutLogo::Cleared => return Ok(Image::new()),
            AboutLogo::Pixels(p) => {
                let d = p.dimensions();
                let (w, h) = if self.style() == AboutDialogStyle::Tabs { (172., 116.) } else { (100., 100.) };
                let fit = (w / f64::from(d.width())).min(h / f64::from(d.height())).min(1.);
                let logical = |v| (f64::from(v) * fit).round().max(1.) as u32;
                let size = PixelDimensions::new(logical(d.width()), logical(d.height()))?;
                return Ok(Image::new_from_scaled_pixels(p.clone(), size)?);
            }
            AboutLogo::DefaultIcons(list) => {
                let target = crate::icon_set::IconSizes::new().lookup(IconSize::DIALOG)
                    .and_then(|(_, h)| u32::try_from(h).ok()).unwrap_or(48);
                return Ok(list.iter().min_by_key(|p| p.dimensions().height().abs_diff(target))
                    .map_or_else(Image::new, |p| Image::new_from_pixels(p.clone())));
            }
            AboutLogo::IconName(name) => name,
        };
        let theme = theme.ok_or_else(|| dlg_err(ErrorKind::Unavailable, "missing icon theme"))?;
        let image = Image::new();
        image.set_icon_provider(Some(Rc::new(theme.clone())))?;
        image.set_pixel_size(logo_pixel_size(&theme.get_icon_sizes(name)))?;
        image.set_from_icon_name(Some(name), IconSize::DIALOG)?;
        Ok(image)
    }

    fn link_forwarder(&self) -> impl Fn(&String) -> bool + 'static {
        let weak = self.downgrade();
        move |uri: &String| { if let Some(a) = weak.upgrade() { a.activate_link(uri); } true }
    }

    fn pack_link(&self, parent: &WidgetBox, uri: &str, caption: &str) -> Result<LinkButton, ToolkitError> {
        let link = LinkButton::new_with_label(uri, Some(caption))?;
        let (weak, target) = (self.downgrade(), uri.to_owned());
        link.connect_activate_link(move |_| { if let Some(a) = weak.upgrade() { a.activate_link(&target); } true });
        pack(parent, OwnedWidget::new(link.clone()))?;
        Ok(link)
    }

    fn credits_page(&self) -> Result<Rc<CreditsPage>, ToolkitError> {
        if let Some(p) = self.inner.credits_page.borrow().clone() { return Ok(p); }
        let grid = Grid::new();
        grid.set_row_spacing(CREDITS_ROW_SPACING);
        grid.set_column_spacing(CREDITS_COL_SPACING);
        set_alignment(&grid.widget(), WidgetAlignment::Center, WidgetAlignment::Start);
        grid.widget().set_margins(WidgetMargins { left: CREDITS_BORDER, right: CREDITS_BORDER, top: CREDITS_BORDER, bottom: CREDITS_BORDER });
        grid.widget().set_visible(true)?;
        let scrolled = ScrolledWindow::new()?;
        scrolled.set_policies(ScrolledWindowPolicies { horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic })?;
        scrolled.set_child(Some(OwnedWidget::new(grid.clone())))?;
        if let Some(vp) = scrolled.viewport() { vp.widget().get_style_context()?.add_class("about-pages")?; }
        scrolled.widget().set_margins(WidgetMargins { left: 18, right: 18, top: 14, bottom: 14 });
        scrolled.widget().set_visible(true)?;
        let root = WidgetBox::new(BoxOrientation::Vertical, CREDITS_PAGE_SPACING);
        root.widget().set_no_show_all(true)?;
        root.pack_start(OwnedWidget::new(scrolled), true, true, 0)?;
        let page = Rc::new(CreditsPage { root, grid, initialized: Cell::new(false), attached: RefCell::new(None) });
        self.inner.credits_page.replace(Some(page.clone()));
        Ok(page)
    }

    fn populate_credits_once(&self) -> Result<(), ToolkitError> {
        let Some(page) = self.inner.credits_page.borrow().clone() else { return Ok(()); };
        if page.initialized.replace(true) { return Ok(()); }
        let m = self.metadata().clone();
        let translators = m.translators();
        let mut sections = Vec::new();
        for (heading, people) in [
            ("Created by", &m.authors), ("Documented by", &m.documenters),
            ("Translated by", &translators), ("Artwork by", &m.artists),
        ] {
            if let Some(p) = people { sections.push((self.translate(heading)?, p.clone())); }
        }
        for s in &m.credit_sections { sections.push((s.name.to_string(), s.people.clone())); }
        let mut row = 0;
        for (heading, people) in &sections { self.pack_credit_section(&page.grid, &mut row, heading, people)?; }
        Ok(())
    }

    fn pack_credit_section(&self, grid: &Grid, row: &mut i32, heading: &str, people: &[Arc<str>]) -> Result<(), ToolkitError> {
        let title = markup_label(format!("{SMALL_OPEN}{heading}{SMALL_CLOSE}"))?;
        set_alignment(&title.widget(), WidgetAlignment::End, WidgetAlignment::Center);
        attach(grid, &title, 0, *row)?;
        title.widget().set_visible(true)?;
        for person in people {
            let label = markup_label(format_about_credit_markup(person))?;
            label.set_selectable(true)?;
            set_alignment(&label.widget(), WidgetAlignment::Start, WidgetAlignment::Center);
            label.connect_activate_link(self.link_forwarder());
            attach(grid, &label, 1, *row)?;
            label.widget().set_visible(true)?;
            *row += 1;
        }
        attach(grid, &Label::new(""), 1, *row)?;
        *row += 1;
        Ok(())
    }
}

fn default_program_name(defaults: &AboutDefaults) -> Option<Arc<str>> {
    defaults.program_name.clone().or_else(|| defaults.program.as_ref()?.get_application_name().map(Arc::from))
}

fn logo_pixel_size(sizes: &[i32]) -> i32 {
    let largest = *LOGO_SIZE_STEPS.last().unwrap();
    let mut best = 0;
    for &size in sizes {
        if size >= largest || size == SCALABLE_ICON_SIZE { return largest; }
        let step = LOGO_SIZE_STEPS.iter().rev().copied().find(|s| size >= *s).unwrap_or(LOGO_SIZE_STEPS[0]);
        best = best.max(step);
    }
    best
}

fn allow_invalid_markup<T>(result: Result<T, WidgetError>) -> Result<(), ToolkitError> {
    match result {
        Ok(_) => Ok(()),
        Err(ref e) if e.has_tag("widget: invalid markup") || e.is(ErrorKind::InvalidText) => Ok(()),
        Err(e) => Err(e),
    }
}

fn markup_label(markup: String) -> Result<Label, ToolkitError> {
    let label = Label::new(markup);
    allow_invalid_markup(label.set_use_markup(true))?;
    Ok(label)
}

fn set_alignment(w: &WidgetState, h: WidgetAlignment, v: WidgetAlignment) {
    w.set_alignment(WidgetLayoutAxis::Horizontal, h);
    w.set_alignment(WidgetLayoutAxis::Vertical, v);
}

fn attach(grid: &Grid, label: &Label, col: i32, row: i32) -> Result<(), ToolkitError> {
    grid.attach_object(OwnedWidget::new(label.clone()), GridAttachment::new(col, row, 1, 1)?)?;
    Ok(())
}

fn pack(parent: &WidgetBox, obj: OwnedWidget) -> Result<(), ToolkitError> {
    obj.widget_state().set_visible(true)?;
    parent.pack_start(obj, false, true, 0)?;
    Ok(())
}

fn pack_label(parent: &WidgetBox, text: &str, x: f32) -> Result<Label, ToolkitError> {
    let label = Label::new(text.to_owned());
    label.set_selectable(true)?;
    label.set_line_wrap(true)?;
    label.set_xalign(x);
    if x == 0.5 { label.set_justify(LabelJustification::Center)?; }
    pack(parent, OwnedWidget::new(label.clone()))?;
    Ok(label)
}

fn format_about_translation(format: &str, values: &[&str]) -> Result<String, ToolkitError> {
    let bad = || dlg_err(ErrorKind::InvalidText, "invalid about translation format");
    let bytes = format.as_bytes();
    let (mut out, mut cur, mut next_arg) = (String::new(), 0, 0);
    while let Some(rel) = format[cur..].find('%') {
        let start = cur + rel;
        out.push_str(&format[cur..start]);
        cur = start + 1;
        if bytes.get(cur) == Some(&b'%') { out.push('%'); cur += 1; continue; }
        let num_start = cur;
        let num = format_number(bytes, &mut cur)?;
        let arg = if bytes.get(cur) == Some(&b'$') {
            cur += 1;
            num.and_then(|n| n.checked_sub(1)).ok_or_else(bad)?
        } else {
            cur = num_start;
            next_arg += 1;
            next_arg - 1
        };
        let left = bytes.get(cur) == Some(&b'-');
        cur += usize::from(left);
        let width = format_number(bytes, &mut cur)?.unwrap_or(0);
        let prec = if bytes.get(cur) == Some(&b'.') { cur += 1; Some(format_number(bytes, &mut cur)?.unwrap_or(0)) } else { None };
        if bytes.get(cur) != Some(&b's') { return Err(bad()); }
        cur += 1;
        let val = values.get(arg).ok_or_else(bad)?;
        let len = prec.map_or(val.len(), |p| p.min(val.len()));
        let text = val.get(..len).ok_or_else(bad)?;
        let pad = " ".repeat(width.saturating_sub(len));
        if left { out.push_str(text); out.push_str(&pad); } else { out.push_str(&pad); out.push_str(text); }
    }
    out.push_str(&format[cur..]);
    Ok(out)
}

fn format_number(bytes: &[u8], cur: &mut usize) -> Result<Option<usize>, ToolkitError> {
    let mut num = None;
    while let Some(&d) = bytes.get(*cur).filter(|b| b.is_ascii_digit()) {
        let v = num.unwrap_or(0) * 10 + usize::from(d - b'0');
        if v > MAX_FORMAT_NUMBER { return Err(dlg_err(ErrorKind::InvalidText, "invalid about translation format")); }
        num = Some(v);
        *cur += 1;
    }
    Ok(num)
}

pub fn format_about_credit_markup(person: &str) -> String {
    let mut markup = String::from(SMALL_OPEN);
    let mut rem = person;
    while !rem.is_empty() {
        let bracket = rem.find('<').and_then(|s| Some((s, s + rem[s..].find('>')?)));
        let uri = [rem.find("http://"), rem.find("https://")].into_iter().flatten().min();
        let selected = match (uri, bracket) {
            (Some(s), b) if b.is_none_or(|(a, _)| s < a) => {
                let e = rem[s..].find([' ', '\n', '\t']).map_or(rem.len(), |e| s + e);
                Some((s, e, false))
            }
            (_, Some((s, _))) if matches!(rem.as_bytes().get(s..s + 3), Some(b"<a " | b"<A ")) => None,
            (_, Some((s, e))) => Some((s, e, true)),
            _ => None,
        };
        let Some((s, e, email)) = selected else { markup.push_str(rem); break; };
        let name = crate::text_markup::escape_text(rem[..s].trim_matches(|c: char| c.is_ascii_whitespace()));
        let link = &rem[s + usize::from(email)..e];
        markup.push_str("<a href=\"");
        if email {
            markup.push_str("mailto:");
            for b in link.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { markup.push(char::from(b)); }
                else { let _ = write!(markup, "%{b:02X}"); }
            }
        } else {
            markup.push_str(link);
        }
        let caption = if name.is_empty() { link } else { &name };
        let _ = write!(markup, "\">{caption}</a>");
        rem = &rem[e + usize::from(email)..];
    }
    markup.push_str(SMALL_CLOSE);
    markup
}

fn default_icon_logo(window: &Window) -> Option<AboutLogo> {
    let list = window.environment().get_default_icon_list();
    (!list.is_empty()).then_some(AboutLogo::DefaultIcons(list))
}

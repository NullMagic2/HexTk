//! Module: hex_toolkit.tests.verify_gtk.s03.support
//! Purpose: Share the gtk3-s03 probe row keys, the styled label fixture and the display closer
//! of the style, theming, icon and painting sweeps of round 3.
//! Created: 2026-12-01
//! Architecture: Rows are "member|step|value" (V/probes/gtk3-s03/*.c). A Styled label carries
//! one user-priority provider and class, as the probes' labels do. Closer closes every display
//! of a scene's runtime when dropped (s02 lesson: leaked connections exhaust the shared Xvfb).

use crate::fixture::bind_text_services;
use crate::gtk_k07_support::show_color;
use crate::sweep::{Phase, Placed, Scene, Sweep};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::css::CssProvider;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;

/// The key fields of every gtk3-s03 probe row: member and step.
pub const KEY_FIELDS: usize = 2;

pub struct Closer(ApplicationRuntime);

impl Closer {
    pub fn new(scene: &Scene) -> Self {
        Self(scene.runtime().clone())
    }
}

impl Drop for Closer {
    fn drop(&mut self) {
        for display in self.0.display_manager().list_displays() {
            display.close();
        }
    }
}

/// A label with one user provider and class in a lifecycle phase; its context is taken while it
/// is live, as the probes take it before the transition. The toplevel is destroyed on drop.
pub struct Styled {
    pub label: Label,
    pub context: StyleContext,
    _provider: CssProvider,
    pub placed: Placed,
    _owned: OwnedWidget,
}

impl Styled {
    pub fn new(scene: &Scene, phase: Phase, css: &str, class: &str) -> Self {
        let label = Label::new("k07");
        let owned = OwnedWidget::new(label.clone());
        let placed = if phase == Phase::Unrealized {
            bind_text_services(&label.widget());
            scene.place(&owned, Phase::Unrealized)
        } else {
            scene.place(&owned, Phase::Mapped)
        };
        let context = label.widget().get_style_context().unwrap();
        let provider = CssProvider::new();
        provider
            .load_from_data(css, STYLE_PROVIDER_PRIORITY_USER)
            .unwrap();
        context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
        context.add_class(class).unwrap();
        match phase {
            Phase::Hidden => label.widget().hide().unwrap(),
            Phase::Destroyed => label.widget().destroy(),
            Phase::OwnerDropped => placed.window().unwrap().widget().destroy(),
            _ => {}
        }
        Self {
            label,
            context,
            _provider: provider,
            placed,
            _owned: owned,
        }
    }
}

/// Probe rows checked by member and step; one failing row does not hide the others.
pub struct Rows<'a> {
    pub sweep: &'a mut Sweep,
    pub table: &'a crate::sweep::ProbeTable,
}

impl Rows<'_> {
    pub fn check(&mut self, member: &str, step: &str, got: impl Into<String>) {
        let key = format!("{member}|{step}");
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, "probe", got.into(), want);
    }

    /// Checks a row under a second route ("engine", "valist") against the same probe value.
    pub fn check_as(&mut self, member: &str, step: &str, how: &str, got: impl Into<String>) {
        let key = format!("{member}|{step}");
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, how, got.into(), want);
    }
}

/// A query's value, or "error" so one failing member does not hide the other rows.
pub fn shown<T, E>(result: Result<T, E>, show: impl FnOnce(T) -> String) -> String {
    result.map_or_else(|_| "error".to_owned(), show)
}

/// "true rgb(..)" for a found colour; GTK leaves the probe's sentinel untouched on a miss.
pub fn found_color<E>(
    color: Result<Option<hex_toolkit::color::ProfiledColor>, E>,
    sentinel: &str,
) -> String {
    match color {
        Ok(Some(color)) => format!("true {}", show_color(&color)),
        _ => format!("false {sentinel}"),
    }
}

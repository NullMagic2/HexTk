//! Module: hex_toolkit.tests.verify_gtk.k01.overrides
//! Purpose: Sweep the GtkWidget color overrides (override_* and modify_*) through every
//! lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: For each phase a fresh base widget gets one override; the row records the
//! style context's normal-state color (RGBA bytes) right after it and whether clearing the
//! override restores the color read before. Rows are compared with probes/widget_overrides.out
//! printed by V/probes/gtk-k01/widget_overrides.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::widget::{WidgetLegacyState, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathState;

const TABLE: &str = include_str!("probes/widget_overrides.out");
const KEY_FIELDS: usize = 2;
const FULL: u16 = u16::MAX;
/// Destroy retires the style context in HexTk, so after destroy the color reads as an error and
/// the overrides are refused; GTK keeps styling a destroyed widget.
const DESTROYED_ROW: &str = "error|true";

fn rgba(red: f64, green: f64, blue: f64) -> GdkRgba {
    GdkRgba {
        red,
        green,
        blue,
        alpha: 1.0,
    }
}

fn legacy(red: u16, green: u16, blue: u16) -> GdkColor {
    GdkColor {
        pixel: 0,
        red,
        green,
        blue,
    }
}

/// The style context's normal color or background color as "r,g,b,a" bytes.
fn read(widget: &WidgetState, background: bool) -> String {
    let Ok(context) = widget.get_style_context() else {
        return "error".to_owned();
    };
    let color = if background {
        context.get_background_color(WidgetPathState::NORMAL)
    } else {
        context.get_color(WidgetPathState::NORMAL)
    };
    match color {
        Ok(color) => {
            let pixel = color.to_pixel();
            format!(
                "{},{},{},{}",
                pixel.red, pixel.green, pixel.blue, pixel.alpha
            )
        }
        Err(_) => "error".to_owned(),
    }
}

/// One override: the color right after it and whether clearing restores the earlier color.
fn row(widget: &WidgetState, background: bool, set: impl Fn(bool)) -> String {
    let before = read(widget, background);
    set(true);
    let after = read(widget, background);
    set(false);
    format!("{after}|{}", before == read(widget, background))
}

fn rows(widget: &WidgetState) -> Vec<(&'static str, String)> {
    let normal = WidgetPathState::NORMAL;
    let legacy_normal = WidgetLegacyState::Normal;
    vec![
        (
            "override_color",
            row(widget, false, |on| {
                let _ = widget.override_color(normal, on.then(|| rgba(1.0, 0.0, 0.0)));
            }),
        ),
        (
            "override_background_color",
            row(widget, true, |on| {
                let color = on.then(|| rgba(0.0, 0.0, 1.0));
                let _ = widget.override_background_color(normal, color);
            }),
        ),
        (
            "modify_fg",
            row(widget, false, |on| {
                let _ = widget.modify_fg(legacy_normal, on.then(|| legacy(0, FULL, 0)));
            }),
        ),
        (
            "modify_bg",
            row(widget, true, |on| {
                let _ = widget.modify_bg(legacy_normal, on.then(|| legacy(FULL, FULL, 0)));
            }),
        ),
    ]
}

#[test]
fn color_overrides_apply_and_clear_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("color overrides");
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            for (member, got) in rows(&widget) {
                let want = if phase == Phase::Destroyed {
                    DESTROYED_ROW
                } else {
                    table.want(&format!("{}|{member}", phase.label()))
                };
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

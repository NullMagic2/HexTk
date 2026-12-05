//! Module: hex_toolkit.tests.verify_gtk.s01.legacy
//! Purpose: Sweep deprecated GtkWidget style members at their limits against GTK 3.24 in every
//! phase: modify_font with a family-only font, NULL and twice, override_font NULL, style_attach,
//! style_get and style_get_valist of two properties, style_get_property of an unknown name and
//! of an unset color.
//! Created: 2026-11-30
//! Architecture: probes/style4.out (V/probes/gtk3-s01/style4.c). GTK applies a modified font
//! at the next style update, so the font rows compare acceptance (criticals) only; an error
//! result stands for GTK's critical.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::text_attributes::TextFontDescriptionValue;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/style4.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const UNTOUCHED: i32 = -7;
/// Terminal destroy: a destroyed widget's style context and text context are retired, so its
/// font writes and style reads are refused; GTK's disposed widget still answers them.
const DESTROYED_ROWS: [(&str, &str); 8] = [
    ("modify_font family only", "-|crit=1"),
    ("modify_font null", "-|crit=1"),
    ("modify_font twice", "-|crit=2"),
    ("override_font null", "-|crit=3"),
    ("style_get two", "-7 7|crit=1"),
    ("style_get_valist two", "-7 7|crit=1"),
    ("style_get_property unknown", "-7|crit=1"),
    ("style_get_property unset color", "null|crit=1"),
];
/// Font rows: GTK shows a modified font only after the next style update.
const FONT_ROWS: [&str; 4] = [
    "modify_font family only",
    "modify_font null",
    "modify_font twice",
    "override_font null",
];

fn crit<T, E>(results: &[&Result<T, E>]) -> usize {
    results.iter().filter(|result| result.is_err()).count()
}

fn rows(scene: &Scene, phase: Phase) -> Vec<(&'static str, String)> {
    let widget = WidgetState::new();
    let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    scene.settle_for(SETTLE);
    let serif = TextFontDescriptionValue::from_string("Serif").unwrap();
    let sized = TextFontDescriptionValue::from_string("Serif 17").unwrap();
    let mut rows = Vec::new();
    let first = widget.modify_font(Some(&serif));
    let row = format!("-|crit={}", crit(&[&first]));
    rows.push(("modify_font family only", row));
    let reset = widget.modify_font(None);
    let row = format!("-|crit={}", crit(&[&reset]));
    rows.push(("modify_font null", row));
    let (a, b) = (
        widget.modify_font(Some(&sized)),
        widget.modify_font(Some(&sized)),
    );
    let row = format!("-|crit={}", crit(&[&a, &b]));
    rows.push(("modify_font twice", row));
    let calls = [
        widget.modify_font(None),
        widget.override_font(Some(&sized)),
        widget.override_font(None),
    ];
    let errors = calls.iter().filter(|result| result.is_err()).count();
    let row = format!("-|crit={errors}");
    rows.push(("override_font null", row));
    let attach = widget.style_attach();
    rows.push(("style_attach", format!("-|crit={}", crit(&[&attach]))));
    let two = widget.style_get(&["focus-line-width", "interior-focus"]);
    let row = match two.as_deref() {
        Ok([StyleValue::Number(width), StyleValue::Bool(interior)]) => {
            format!("{width} {}|crit=0", u8::from(*interior))
        }
        _ => format!("{UNTOUCHED} 7|crit=1"),
    };
    rows.push(("style_get two", row));
    let two = widget.style_get_valist(&["focus-line-width", "interior-focus"]);
    let row = match two.as_deref() {
        Ok([StyleValue::Number(width), StyleValue::Bool(interior)]) => {
            format!("{width} {}|crit=0", u8::from(*interior))
        }
        _ => format!("{UNTOUCHED} 7|crit=1"),
    };
    rows.push(("style_get_valist two", row));
    let unknown = widget.style_get_property("s01-unknown");
    let row = match unknown {
        Ok(StyleValue::Number(value)) => format!("{value}|crit=0"),
        Ok(_) => "?|crit=0".to_owned(),
        Err(_) => format!("{UNTOUCHED}|crit={}", u8::from(widget.is_destroyed())),
    };
    rows.push(("style_get_property unknown", row));
    let color = widget.style_get_property("link-color");
    let row = match color {
        Ok(StyleValue::Color(_)) => "set|crit=0".to_owned(),
        Ok(_) => "null|crit=0".to_owned(),
        Err(_) => "null|crit=1".to_owned(),
    };
    rows.push(("style_get_property unset color", row));
    rows
}

#[test]
fn legacy_style_members_take_their_limits_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("legacy style members at their limits");
        for phase in Phase::ALL {
            for (member, got) in rows(&scene, phase) {
                // gtk_widget_style_get is the probe's valist call for both rows.
                let probe_member = member.replace("style_get_valist", "style_get");
                let gtk = table.want(&format!("{}|{probe_member}", phase.label()));
                let acceptance = format!("-|{}", gtk.rsplit('|').next().unwrap_or_default());
                let mut want = if FONT_ROWS.contains(&member) {
                    acceptance.as_str()
                } else {
                    gtk
                };
                if phase == Phase::Destroyed {
                    if let Some((_, named)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == member) {
                        want = named;
                    }
                }
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

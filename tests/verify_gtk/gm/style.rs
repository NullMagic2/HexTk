//! Module: hex_toolkit.tests.verify_gtk.gm.style
//! Purpose: Check GtkWidget's deprecated "style" property notifications against GTK 3.24: every
//! property write notifies (an equal one too), the typed set_style and style changes never do.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/stylegm.out (V/probes/gtk-missing/stylegm.c): a plain widget
//! in each phase whose legacy style was ensured; the log holds its notify names and style-set.
//! "same" stands for a readable legacy style (GTK keeps one style object throughout). The notify
//! sweep compares notify names; style-set is the ignored test's (widget/style.rs deviation).

use crate::fixture::on_scenario_stack;
use crate::gtk_gm_support::{Closer, Log, filtered};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::legacy_style::LegacyStyle;
use hex_toolkit::widget::{WidgetPropertyValue, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/stylegm.out");
const KEY_FIELDS: usize = 3;
const STYLE_SETTLE: Duration = Duration::from_millis(20);
/// Terminal destroy: a destroyed widget's legacy style is retired (reads "other") and every
/// write is refused, so the property writes notify nothing where GTK still notifies.
const DESTROYED_ROWS: [(&str, &str); 11] = [
    ("start", "other|[]"),
    ("property style null", "other|[]"),
    ("property style null again", "other|[]"),
    ("property style other", "other|[]"),
    ("property style own", "other|[]"),
    ("set_style other", "other|[]"),
    ("set_style null", "other|[]"),
    ("ensure_style", "other|[]"),
    ("style class added", "other|[]"),
    ("name set", "other|[]"),
    ("reset_style", "other|[]"),
];

/// Runs the probe's steps in every phase; keep picks the compared log entries.
fn sweep_style(title: &'static str, keep: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(STYLE_SETTLE);
            let _ = widget.ensure_style();
            let own = widget.get_style().ok();
            let log = Log::default();
            let sink = log.clone();
            widget.connect_notify(None, move |event| sink.push(format!("n:{}", event.name)));
            let sink = log.clone();
            let _ = widget.connect_style_set(move |previous| {
                let previous = if previous.is_some() { "style" } else { "null" };
                sink.push(format!("style-set({previous})"));
            });
            let label = phase.label();
            let row = |step: &str, sweep: &mut Sweep| {
                let same = if widget.get_style().is_ok() {
                    "same"
                } else {
                    "other"
                };
                let got = format!("{same}|{}", filtered(&log.take(), keep));
                let want = match phase {
                    Phase::Destroyed => DESTROYED_ROWS
                        .iter()
                        .find(|(name, _)| *name == step)
                        .map(|(_, row)| *row)
                        .unwrap(),
                    _ => table.want(&format!("style|{label}|{step}")),
                };
                let (same, entries) = want.split_once('|').unwrap();
                let want = format!("{same}|{}", filtered(entries, keep));
                sweep.check(step, label, got, want);
            };
            let write = |value: Option<LegacyStyle>| {
                let _ = widget.set_property("style", WidgetPropertyValue::Style(value));
            };
            row("start", &mut sweep);
            write(None);
            row("property style null", &mut sweep);
            write(None);
            row("property style null again", &mut sweep);
            let other = LegacyStyle::default();
            write(Some(other.clone()));
            row("property style other", &mut sweep);
            write(own.clone());
            row("property style own", &mut sweep);
            let _ = widget.set_style(Some(&other));
            row("set_style other", &mut sweep);
            let _ = widget.set_style(None);
            row("set_style null", &mut sweep);
            let _ = widget.ensure_style();
            row("ensure_style", &mut sweep);
            if let Ok(context) = widget.get_style_context() {
                let _ = context.add_class("gm-extra");
            }
            scene.settle_for(STYLE_SETTLE);
            row("style class added", &mut sweep);
            let _ = widget.set_name(Some("gm-named"));
            scene.settle_for(STYLE_SETTLE);
            row("name set", &mut sweep);
            let _ = widget.reset_style();
            scene.settle_for(STYLE_SETTLE);
            row("reset_style", &mut sweep);
        }
        sweep.finish();
    });
}

#[test]
fn widget_style_property_writes_notify_every_time_and_nothing_else_does_like_gtk() {
    sweep_style("widget style notifications", |entry| {
        entry.starts_with("n:")
    });
}

#[test]
fn widget_style_changes_emit_style_set_only_like_gtk() {
    sweep_style("widget style-set emissions", |_| true);
}

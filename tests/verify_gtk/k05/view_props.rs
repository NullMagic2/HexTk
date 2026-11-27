//! Module: hex_toolkit.tests.verify_gtk.k05.view_props
//! Purpose: Sweep the GtkTreeView properties (default, round trip, notify on a change and on an
//! equal write) and the writes GObject's paramspecs refuse, in every widget phase, against GTK
//! 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh view over the probes' list (probes/view_props.out from
//! V/probes/gtk-k05/view_props.c): read, TreeView::set_property, read back, write again. A
//! destroyed view refuses every write under HexTk's terminal-destroy rule.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{list_store, view_with};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::ColumnModel;
use hex_toolkit::tree_view::{
    TreeView, TreeViewGridLines, TreeViewProperty as P, TreeViewValue as V,
};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/view_props.out");
const KEY_FIELDS: usize = 2;
const SAMPLE_INDENTATION: i32 = 7;
const SAMPLE_SEARCH_COLUMN: i32 = 1;
/// GtkTreeView's Ubuntu property is write-only: GTK cannot read it back, so its rows compare
/// the notifications only (the probe printed GObject's unreadable default, false).
const WRITE_ONLY: &str = "ubuntu-almost-fixed-height-mode";

pub fn show(value: V) -> String {
    match value {
        V::Bool(value) => value.to_string(),
        V::I32(value) => value.to_string(),
        V::Model(model) => if model.is_some() { "object" } else { "null" }.to_owned(),
        V::Column(column) => if column.is_some() { "object" } else { "null" }.to_owned(),
        V::GridLines(lines) => match lines {
            TreeViewGridLines::None => "none",
            TreeViewGridLines::Horizontal => "horizontal",
            TreeViewGridLines::Vertical => "vertical",
            TreeViewGridLines::Both => "both",
        }
        .to_owned(),
    }
}

fn sample(property: P, extra: &TreeViewColumn, other: &ColumnModel) -> V {
    match property {
        P::GridLines => V::GridLines(TreeViewGridLines::Both),
        P::ExpanderColumn => V::Column(Some(extra.clone())),
        P::Model => V::Model(Some(other.clone())),
        P::LevelIndentation => V::I32(SAMPLE_INDENTATION),
        P::SearchColumn => V::I32(SAMPLE_SEARCH_COLUMN),
        P::TooltipColumn => V::I32(0),
        P::EnableSearch | P::HeadersClickable | P::HeadersVisible | P::ShowExpanders => {
            V::Bool(false)
        }
        _ => V::Bool(true),
    }
}

/// Destroyed row under HexTk's terminal-destroy rule: every write is refused, so the value the
/// destroy left (GTK's first field) reads before and after and nothing notifies.
fn terminal_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

fn placed_view(scene: &Scene, phase: Phase) -> (TreeView, TreeViewColumn, crate::sweep::Placed) {
    let (view, extra) = view_with(&list_store(3));
    let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
    (view, extra, placed)
}

fn sweep_properties(title: &'static str, names: &'static [P]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let other = list_store(0).model().clone();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for property in names {
                let (view, extra, _placed) = placed_view(&scene, phase);
                let name = property.name();
                let default = show(view.get_property(*property));
                let notes = Notes::watch(&view.widget());
                let _ = view.set_property(*property, sample(*property, &extra, &other));
                let after = show(view.get_property(*property));
                let first = notes.take();
                let _ = view.set_property(*property, sample(*property, &extra, &other));
                let second = notes.take();
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Destroyed {
                    want = terminal_row(&want);
                }
                let got = if name == WRITE_ONLY {
                    let fields: Vec<&str> = want.split('|').collect();
                    format!("{}|{}|{first}|{second}", fields[0], fields[1])
                } else {
                    format!("{default}|{after}|{first}|{second}")
                };
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_view_flag_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "tree view flags",
        &[
            P::ActivateOnSingleClick,
            P::EnableSearch,
            P::EnableTreeLines,
            P::HoverExpand,
            P::HoverSelection,
            P::RubberBanding,
            P::RulesHint,
            P::ShowExpanders,
            P::UbuntuAlmostFixedHeightMode,
        ],
    );
}

#[test]
fn tree_view_header_and_layout_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "tree view layout properties",
        &[
            P::GridLines,
            P::FixedHeightMode,
            P::HeadersClickable,
            P::HeadersVisible,
            P::LevelIndentation,
            P::Reorderable,
        ],
    );
}

#[test]
fn tree_view_model_and_column_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "tree view model properties",
        &[
            P::ExpanderColumn,
            P::Model,
            P::SearchColumn,
            P::TooltipColumn,
        ],
    );
}

#[test]
fn tree_view_out_of_range_property_writes_are_refused_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("tree view refused writes");
        let refused = [
            (P::LevelIndentation, -1),
            (P::SearchColumn, -2),
            (P::TooltipColumn, -2),
        ];
        for phase in Phase::ALL {
            for (property, value) in refused {
                let (view, _extra, _placed) = placed_view(&scene, phase);
                let notes = Notes::watch(&view.widget());
                let error = view.set_property(property, V::I32(value)).is_err();
                let got = format!("{}|{}", show(view.get_property(property)), notes.take());
                let key = format!("{}|bad:{}", phase.label(), property.name());
                sweep.check(
                    property.name(),
                    phase.label(),
                    got.as_str(),
                    table.want(&key),
                );
                sweep.check(property.name(), "typed refusal", error, true);
            }
        }
        sweep.finish();
    });
}

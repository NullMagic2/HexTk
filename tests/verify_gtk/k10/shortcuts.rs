//! Module: hex_toolkit.tests.verify_gtk.k10.shortcuts
//! Purpose: Sweep GtkShortcutsShortcut property writes (twice, for equal-write notify) in every
//! phase: read-back values and GObject notify names, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/shortcuts.out (V/probes/gtk-k10/shortcuts.c). The GTK log
//! also lists inherited widget properties a write touches (no-show-all, visible); both sides are
//! compared on the shortcut's own properties. The size-group properties are write-only, so
//! GObject notifies nothing for them. GTK's disposed shortcut takes writes; terminal destroy
//! refuses them.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorPolicy, ShortcutDirection, ShortcutType, ShortcutsShortcut, ShortcutsShortcutValue,
};
use hex_toolkit::size_group::{SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/shortcuts.out");
const OWN: [&str; 9] = [
    "accelerator",
    "title",
    "subtitle",
    "subtitle-set",
    "icon",
    "icon-set",
    "direction",
    "shortcut-type",
    "action-name",
];
const PROPS: [&str; 10] = [
    "accelerator",
    "title",
    "subtitle",
    "subtitle-set",
    "icon-set",
    "direction",
    "shortcut-type",
    "action-name",
    "accel-size-group",
    "title-size-group",
];

fn shown(value: ShortcutsShortcutValue) -> String {
    use ShortcutsShortcutValue as V;
    match value {
        V::Subtitle(text) | V::ActionName(text) | V::Accelerator(text) => {
            text.unwrap_or_else(|| "null".into())
        }
        V::Title(text) => text,
        V::Boolean(value) => value.to_string(),
        V::Direction(direction) => match direction {
            ShortcutDirection::Both => "none",
            ShortcutDirection::LeftToRight => "ltr",
            ShortcutDirection::RightToLeft => "rtl",
        }
        .to_owned(),
        V::Kind(kind) => match kind {
            ShortcutType::Accelerator => "accelerator",
            ShortcutType::GesturePinch => "gesture-pinch",
            _ => "other",
        }
        .to_owned(),
        V::Icon(_) | V::SizeGroup(_) => "writeonly".to_owned(),
    }
}

fn written(name: &str) -> ShortcutsShortcutValue {
    use ShortcutsShortcutValue as V;
    match name {
        "accelerator" => V::Accelerator(Some("<Control>a".into())),
        "title" => V::Title("T".into()),
        "subtitle" => V::Subtitle(Some("S".into())),
        "subtitle-set" | "icon-set" => V::Boolean(true),
        "direction" => V::Direction(ShortcutDirection::RightToLeft),
        "shortcut-type" => V::Kind(ShortcutType::GesturePinch),
        "action-name" => V::ActionName(Some("app.x".into())),
        _ => V::SizeGroup(Some(
            SizeGroupRegistry::new()
                .create_group(SizeGroupMode::Horizontal)
                .unwrap(),
        )),
    }
}

/// The probe's log restricted to the shortcut's own properties.
fn own_log(log: &str) -> String {
    let names: Vec<&str> = log
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .filter(|entry| OWN.iter().any(|own| entry.strip_prefix("n:") == Some(own)))
        .collect();
    format!("[{}]", names.join(","))
}

/// The text-valued properties; the others are flags, enums and write-only size groups.
const TEXT_PROPS: [&str; 4] = ["accelerator", "title", "subtitle", "action-name"];

#[test]
fn shortcuts_shortcut_text_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    shortcut_rows(
        |name| TEXT_PROPS.contains(&name),
        "shortcut text properties",
    );
}

#[test]
fn shortcuts_shortcut_flag_type_and_size_group_properties_act_like_gtk_in_every_phase() {
    shortcut_rows(
        |name| !TEXT_PROPS.contains(&name),
        "shortcut flags, types and groups",
    );
}

fn shortcut_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in PROPS {
                if !select(name) {
                    continue;
                }
                let shortcut =
                    ShortcutsShortcut::new(None, "t", AcceleratorPolicy::default()).unwrap();
                let _placed = scene.place(&OwnedWidget::new(shortcut.clone()), phase);
                let log = Log::default();
                let sink = log.clone();
                shortcut.widget().connect_notify(None, move |event| {
                    if OWN.contains(&event.name) {
                        sink.push(&format!("n:{}", event.name));
                    }
                });
                let read = |s: &ShortcutsShortcut| {
                    s.property(name).map_or_else(|_| "error".to_owned(), shown)
                };
                let before = read(&shortcut);
                let _ = shortcut.set_property(name, written(name));
                let _ = shortcut.set_property(name, written(name));
                let got = format!("{before}|{}|{}", read(&shortcut), log.take());
                let gtk = table.want(&format!("sc.{}|{name}", phase.label()));
                let mut fields = gtk.splitn(3, '|');
                let (gtk_before, gtk_after) = (fields.next().unwrap(), fields.next().unwrap());
                let gtk_log = own_log(fields.next().unwrap_or("[]"));
                let live = table.want(&format!("sc.unrealized|{name}"));
                let live_before = live.split('|').next().unwrap_or_default();
                let want = if phase == Phase::Destroyed {
                    // GTK's disposed shortcut lost its labels and still takes the writes;
                    // terminal destroy refuses them and keeps the live default.
                    format!("{live_before}|{live_before}|[]")
                } else {
                    format!("{gtk_before}|{gtk_after}|{gtk_log}")
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

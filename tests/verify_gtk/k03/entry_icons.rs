//! Module: hex_toolkit.tests.verify_gtk.k03.entry_icons
//! Purpose: Sweep the GtkEntry icon properties and icon members of both positions through every
//! phase against GTK 3.24: values, storage types and notify names.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh lazily buffered entry placed in the phase
//! (probes/entry_icons.out from V/probes/gtk-k03/entry_icons.c). Properties are written twice
//! through Entry::set_icon_property; the "after" field adds the position's storage-type.
//! Pixbufs are 4x4 pixels, the gicon a themed "edit-find".

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::placed_entry;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::{Entry, EntryIconPosition, EntryIconPropertyValue};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::{ImageGicon, ImagePixels, ImageStorageType};
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::sync::Arc;

const TABLE: &str = include_str!("probes/entry_icons.out");
const KEY_FIELDS: usize = 2;
const PIXBUF_SIDE: u32 = 4;
const POSITIONS: [(EntryIconPosition, &str); 2] = [
    (EntryIconPosition::Primary, "primary"),
    (EntryIconPosition::Secondary, "secondary"),
];
/// Destroyed member rows (keyed without the position prefix; terminal destroy): every icon
/// setter is refused, the cleared icons stay empty and nothing notifies; GTK's entry commits.
const DESTROYED_MEMBER_ROWS: [(&str, &str); 10] = [
    ("set_icon_from_icon_name", "null empty|[]"),
    ("set_icon_from_gicon", "other empty|[]"),
    ("set_icon_from_pixbuf", "null empty|[]"),
    ("set_icon_from_stock", "null empty|[]"),
    ("clear icon", "null empty|[]"),
    ("set_icon_activatable", "1 1|[]"),
    ("set_icon_sensitive", "1 1|[]"),
    ("set_icon_tooltip_text", "null null 0|[]"),
    ("set_icon_tooltip_markup", "null null 0|[]"),
    ("clear tooltip", "null 0|[]"),
];

/// Destroyed property row under the same rule: GTK's default (first field) reads before and
/// after, beside the empty storage type, and neither write notifies.
fn terminal_property_row(gtk: &str) -> String {
    let default = gtk.split('|').next().unwrap_or_default();
    format!("{default}|{default} empty|[]|[]")
}

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(PIXBUF_SIDE, PIXBUF_SIDE).unwrap();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn gicon() -> Arc<ImageGicon> {
    Arc::new(ImageGicon::Themed(Arc::from([Arc::from("edit-find")])))
}

fn storage_nick(storage: ImageStorageType) -> &'static str {
    match storage {
        ImageStorageType::Empty => "empty",
        ImageStorageType::Pixels => "pixbuf",
        ImageStorageType::IconName => "icon-name",
        ImageStorageType::Gicon => "gicon",
        ImageStorageType::Stock => "stock",
        ImageStorageType::IconSet => "icon-set",
        ImageStorageType::Animation => "animation",
        ImageStorageType::Surface => "surface",
    }
}

fn show(value: Option<EntryIconPropertyValue>) -> String {
    use EntryIconPropertyValue as V;
    match value {
        None => "missing".to_owned(),
        Some(V::Bool(value)) => value.to_string(),
        Some(V::Text(value)) => value.unwrap_or_else(|| "null".to_owned()),
        Some(V::Pixbuf(value)) => if value.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::Gicon(value)) => if value.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::Storage(storage)) => storage_nick(storage).to_owned(),
    }
}

type Sample = fn() -> EntryIconPropertyValue;

fn properties() -> Vec<(&'static str, Sample)> {
    use EntryIconPropertyValue as V;
    vec![
        ("icon-name", || V::Text(Some("edit-find".to_owned()))),
        ("icon-stock", || V::Text(Some("gtk-find".to_owned()))),
        ("icon-gicon", || V::Gicon(Some(gicon()))),
        ("icon-pixbuf", || V::Pixbuf(Some(pixels()))),
        ("icon-activatable", || V::Bool(false)),
        ("icon-sensitive", || V::Bool(false)),
        ("icon-tooltip-text", || V::Text(Some("tip".to_owned()))),
        ("icon-tooltip-markup", || {
            V::Text(Some("<b>tip</b>".to_owned()))
        }),
    ]
}

fn storage(entry: &Entry, position: EntryIconPosition) -> &'static str {
    storage_nick(entry.get_icon_storage_type(position))
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

type Member = fn(&Entry, EntryIconPosition, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_icon_from_icon_name", |e, p, _| {
            let _ = e.set_icon_from_icon_name(p, Some("edit-find"), None);
            let _ = e.set_icon_from_icon_name(p, Some("edit-find"), None);
            let name = e.get_icon_name(p).map(|name| name.to_string());
            format!("{} {}", text(name), storage(e, p))
        }),
        ("set_icon_from_gicon", |e, p, _| {
            let icon = gicon();
            let _ = e.set_icon_from_gicon(p, Some(icon.clone()), None);
            let same = e
                .get_icon_gicon(p)
                .is_some_and(|got| Arc::ptr_eq(&got, &icon));
            format!("{} {}", if same { "same" } else { "other" }, storage(e, p))
        }),
        ("set_icon_from_pixbuf", |e, p, _| {
            e.set_icon_from_pixbuf(p, Some(pixels()));
            let set = if e.get_icon_pixbuf(p).is_some() {
                "pixbuf"
            } else {
                "null"
            };
            format!("{set} {}", storage(e, p))
        }),
        ("set_icon_from_stock", |e, p, _| {
            let _ = e.set_icon_from_stock(p, Some("gtk-find"), None);
            let stock = e.get_icon_stock(p).map(|name| name.to_string());
            format!("{} {}", text(stock), storage(e, p))
        }),
        ("clear icon", |e, p, notes| {
            let _ = e.set_icon_from_icon_name(p, Some("edit-find"), None);
            notes.take();
            let _ = e.set_icon_from_icon_name(p, None, None);
            let name = e.get_icon_name(p).map(|name| name.to_string());
            format!("{} {}", text(name), storage(e, p))
        }),
        ("set_icon_activatable", |e, p, _| {
            let before = i32::from(e.get_icon_activatable(p));
            e.set_icon_activatable(p, false);
            e.set_icon_activatable(p, false);
            format!("{before} {}", i32::from(e.get_icon_activatable(p)))
        }),
        ("set_icon_sensitive", |e, p, _| {
            let before = i32::from(e.get_icon_sensitive(p));
            e.set_icon_sensitive(p, false);
            e.set_icon_sensitive(p, false);
            format!("{before} {}", i32::from(e.get_icon_sensitive(p)))
        }),
        ("set_icon_tooltip_text", |e, p, _| {
            let _ = e.set_icon_tooltip_text(p, Some("tip"));
            let _ = e.set_icon_tooltip_text(p, Some("tip"));
            let (plain, markup) = (e.get_icon_tooltip_text(p), e.get_icon_tooltip_markup(p));
            let has = i32::from(e.widget().get_has_tooltip());
            format!("{} {} {has}", text(plain), text(markup))
        }),
        ("set_icon_tooltip_markup", |e, p, _| {
            let _ = e.set_icon_tooltip_markup(p, Some("<b>m</b>"));
            let _ = e.set_icon_tooltip_markup(p, Some("<b>m</b>"));
            let (plain, markup) = (e.get_icon_tooltip_text(p), e.get_icon_tooltip_markup(p));
            let has = i32::from(e.widget().get_has_tooltip());
            format!("{} {} {has}", text(plain), text(markup))
        }),
        ("clear tooltip", |e, p, notes| {
            let _ = e.set_icon_tooltip_text(p, Some("tip"));
            notes.take();
            let _ = e.set_icon_tooltip_text(p, None);
            let has = i32::from(e.widget().get_has_tooltip());
            format!("{} {has}", text(e.get_icon_tooltip_text(p)))
        }),
        ("empty icon", |e, p, _| {
            let name = e.get_icon_name(p).map(|name| name.to_string());
            let pixbuf = if e.get_icon_pixbuf(p).is_some() {
                "pixbuf"
            } else {
                "null"
            };
            let gicon = if e.get_icon_gicon(p).is_some() {
                "gicon"
            } else {
                "null"
            };
            let stock = if e.get_icon_stock(p).is_some() {
                "stock"
            } else {
                "null"
            };
            format!("{} {pixbuf} {gicon} {stock} {}", text(name), storage(e, p))
        }),
        ("get_icon_area", |e, p, notes| {
            let _ = e.set_icon_from_icon_name(p, Some("edit-find"), None);
            notes.take();
            let area = e.allocated_icon_area(p);
            let sized = area.is_ok_and(|area| area.width > 0 && area.height > 0);
            if sized { "sized" } else { "empty" }.to_owned()
        }),
        ("set_icon_drag_source", |e, p, notes| {
            let _ = e.set_icon_from_icon_name(p, Some("edit-find"), None);
            notes.take();
            let targets = SharedTargetList::new(&[]);
            e.set_icon_drag_source(
                p,
                Some(&targets),
                GdkDragActions::new([GdkDragAction::Copy]),
            );
            e.get_current_icon_drag_source()
                .map_or(-1, |position| position as i32)
                .to_string()
        }),
    ]
}

fn sweep_icons(title: &'static str, position: usize, properties_only: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        let (position, prefix) = POSITIONS[position];
        for phase in Phase::ALL {
            let mut rows: Vec<(String, String)> = Vec::new();
            if properties_only {
                for (suffix, sample) in properties() {
                    let name = format!("{prefix}-{suffix}");
                    let storage_name = format!("{prefix}-icon-storage-type");
                    let (entry, _placed) = placed_entry(&scene, phase);
                    let notes = Notes::watch(&entry.widget());
                    let default = show(entry.icon_property(&name));
                    let value = sample();
                    let _ = entry.set_icon_property(&name, value.clone(), None);
                    let after = format!(
                        "{} {}",
                        show(entry.icon_property(&name)),
                        show(entry.icon_property(&storage_name))
                    );
                    let first = notes.take();
                    let _ = entry.set_icon_property(&name, value, None);
                    rows.push((name, format!("{default}|{after}|{first}|{}", notes.take())));
                }
            } else {
                for (member, run) in members() {
                    let (entry, _placed) = placed_entry(&scene, phase);
                    let notes = Notes::watch(&entry.widget());
                    let result = run(&entry, position, &notes);
                    rows.push((
                        format!("{prefix}:{member}"),
                        format!("{result}|{}", notes.take()),
                    ));
                }
            }
            for (name, got) in rows {
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Destroyed {
                    let member = name.split_once(':').map(|(_, member)| member);
                    match member {
                        Some(member) => {
                            if let Some((_, row)) =
                                DESTROYED_MEMBER_ROWS.iter().find(|(m, _)| *m == member)
                            {
                                want = (*row).to_owned();
                            }
                        }
                        None => want = terminal_property_row(&want),
                    }
                }
                sweep.check(&name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_primary_icon_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_icons("primary icon properties", 0, true);
}

#[test]
fn entry_secondary_icon_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_icons("secondary icon properties", 1, true);
}

#[test]
fn entry_primary_icon_members_act_like_gtk_in_every_phase() {
    sweep_icons("primary icon members", 0, false);
}

#[test]
fn entry_secondary_icon_members_act_like_gtk_in_every_phase() {
    sweep_icons("secondary icon members", 1, false);
}

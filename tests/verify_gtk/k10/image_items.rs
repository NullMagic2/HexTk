//! Module: hex_toolkit.tests.verify_gtk.k10.image_items
//! Purpose: Sweep GtkImageMenuItem image, use-stock, always-show-image and accel-group writes
//! and their notify names in every phase, its constructors and GtkTearoffMenuItem's label.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/imageitem.out (V/probes/gtk-k10/imageitem.c). Each row
//! places a fresh item labelled "i", runs one member and prints the item state and the notify
//! names of its properties. accel-group is write-only, so GObject notifies nothing for it.
//! GTK's disposed item still takes writes; terminal destroy refuses them.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::watch;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{AcceleratorGroup, AcceleratorPolicy};
use hex_toolkit::image::Image;
use hex_toolkit::menu::{ImageMenuEnvironment, ImageMenuItem, TearoffMenuItem};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/imageitem.out");
const PROPS: [&str; 5] = [
    "image",
    "use-stock",
    "always-show-image",
    "accel-group",
    "label",
];
const ROWS: [&str; 6] = [
    "set_image",
    "set_image null",
    "set_use_stock",
    "set_always_show_image",
    "set_accel_group",
    "getters",
];
/// GTK's disposed item takes the writes and notifies; terminal destroy keeps the last state.
const DESTROYED_ROWS: [(&str, &str); 3] = [
    ("set_image", "label=i image=null stock=0 always=0|[]"),
    ("set_use_stock", "label=i image=null stock=0 always=0|[]"),
    (
        "set_always_show_image",
        "label=i image=null stock=0 always=0|[]",
    ),
];

fn state(item: &ImageMenuItem) -> String {
    let label = item.item().get_label().ok().flatten();
    format!(
        "label={} image={} stock={} always={}",
        label.unwrap_or_else(|| "null".into()),
        if item.get_image().is_some() {
            "set"
        } else {
            "null"
        },
        u32::from(item.get_use_stock()),
        u32::from(item.get_always_show_image())
    )
}

/// The native-child replacement cases have their own sweep in mapped and hidden phases.
const REALIZED_IMAGE_ROWS: [&str; 3] = ["set_image", "set_image null", "set_use_stock"];

fn realized(phase: Phase) -> bool {
    matches!(phase, Phase::Mapped | Phase::Hidden)
}

#[test]
fn image_menu_item_members_act_and_notify_like_gtk_in_every_phase() {
    image_rows(
        |phase, name| !(realized(phase) && REALIZED_IMAGE_ROWS.contains(&name)),
        "image menu items",
    );
}

#[test]
fn image_menu_item_takes_an_image_while_realized_like_gtk() {
    image_rows(
        |phase, name| realized(phase) && REALIZED_IMAGE_ROWS.contains(&name),
        "realized image menu items",
    );
}

fn image_rows(select: fn(Phase, &str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in ROWS {
                if !select(phase, name) {
                    continue;
                }
                let item = ImageMenuItem::new_with_label("i").unwrap();
                let image = Image::new();
                if name == "set_image null" {
                    item.set_image(Some(&image)).unwrap();
                }
                let _placed = scene.place(&OwnedWidget::new(item.clone()), phase);
                let log = Log::default();
                watch(&item.widget(), &PROPS, &log);
                match name {
                    "set_image" => {
                        let result = item.set_image(Some(&image));
                        if !matches!(phase, Phase::Destroyed) {
                            assert!(result.is_ok(), "set image in {}: {result:?}", phase.label());
                        }
                        let _ = item.set_image(Some(&image));
                    }
                    "set_image null" => drop(item.set_image(None)),
                    "set_use_stock" => {
                        let result = item.set_use_stock(true);
                        if !matches!(phase, Phase::Destroyed) {
                            assert!(result.is_ok(), "set stock in {}: {result:?}", phase.label());
                        }
                        let _ = item.set_use_stock(true);
                    }
                    "set_always_show_image" => {
                        let _ = item.set_always_show_image(true);
                        let _ = item.set_always_show_image(true);
                    }
                    "set_accel_group" => drop(item.set_accel_group(Some(&group))),
                    _ => {}
                }
                let got = format!("{}|{}", state(&item), log.take());
                let gtk = table.want(&format!("img.{}|{name}", phase.label()));
                let want = match DESTROYED_ROWS.iter().find(|(row, _)| *row == name) {
                    Some((_, row)) if phase == Phase::Destroyed => row,
                    _ => gtk,
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn image_and_tearoff_menu_item_constructors_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("image item constructors");
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "new", format!("{got}|[]").as_str(), want);
        };
        row("new", state(&ImageMenuItem::new().unwrap()));
        let mnemonic = ImageMenuItem::new_with_mnemonic("_Mn").unwrap();
        let underline = mnemonic.item().get_use_underline().unwrap_or(false);
        row(
            "new_with_mnemonic",
            format!("{} uu={}", state(&mnemonic), u32::from(underline)),
        );
        let stock =
            ImageMenuItem::new_from_stock(&ImageMenuEnvironment::default(), "gtk-nosuch", None)
                .unwrap();
        row("new_from_stock unknown", state(&stock));
        let tearoff = TearoffMenuItem::new().unwrap();
        let label = tearoff.menu_item().get_label().ok().flatten();
        row(
            "tearoff new",
            format!("label={}", label.unwrap_or_else(|| "null".into())),
        );
        sweep.finish();
    });
}

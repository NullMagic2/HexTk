//! Module: hex_toolkit.tests.verify_gtk.s05.tooltip
//! Purpose: Sweep the GtkTooltip content setters (markup, icons of every source, custom widget)
//! through the tooltip body's life states against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/tooltip5.out (V/probes/gtk3-s05/tooltip5.c). GTK's tooltip
//! owns a GtkTooltipWindow; HexTk's owns the WidgetBox body the tooltip service presents. States:
//! fresh (never shown), mapped (body shown in a mapped toplevel), hidden and destroyed. After each
//! setter the label text and visibility, image storage and visibility and the custom widget's
//! parent and visibility are printed. One custom label serves every state, as in the probe.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{ImageGicon, ImagePixels, ImageStorageType};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tooltip::{Tooltip, TooltipError};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/tooltip5.out");
const ICON_SIDE: u32 = 8;
const BLUE: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: u8::MAX,
    alpha: u8::MAX,
};
const STEPS: [&str; 14] = [
    "set_markup",
    "set_markup invalid",
    "set_markup null",
    "set_icon",
    "set_icon null",
    "set_icon_from_icon_name",
    "set_icon_from_icon_name null",
    "set_icon_from_stock",
    "set_icon_from_stock null",
    "set_icon_from_gicon",
    "set_icon_from_gicon null",
    "set_custom",
    "set_custom again",
    "set_custom null",
];
/// GTK 3.24.52 crashes on every setter of a disposed tooltip (its window is gone); terminal
/// destroy refuses them with TooltipError::Destroyed.
const DESTROYED: &str = "refused";

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, BLUE).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn run_step(tooltip: &Tooltip, custom: &OwnedWidget, step: usize) -> Result<(), TooltipError> {
    let themed = || Arc::new(ImageGicon::Themed(Arc::from([Arc::from("document-open")])));
    match step {
        0 => tooltip.set_markup(Some("<b>m</b> tip")),
        1 => tooltip.set_markup(Some("<b>broken")),
        2 => tooltip.set_markup(None),
        3 => tooltip.set_icon(Some(pixels())),
        4 => tooltip.set_icon(None),
        5 => tooltip.set_icon_from_icon_name(Some("document-open"), IconSize::MENU),
        6 => tooltip.set_icon_from_icon_name(None, IconSize::MENU),
        7 => tooltip.set_icon_from_stock(Some("gtk-ok"), IconSize::BUTTON),
        8 => tooltip.set_icon_from_stock(None, IconSize::BUTTON),
        9 => tooltip.set_icon_from_gicon(Some(themed()), IconSize::DIALOG),
        10 => tooltip.set_icon_from_gicon(None, IconSize::DIALOG),
        11 | 12 => tooltip.set_custom(Some(custom)),
        _ => tooltip.set_custom(None),
    }
}

fn storage(kind: ImageStorageType) -> &'static str {
    match kind {
        ImageStorageType::Empty => "empty",
        ImageStorageType::Pixels => "pixbuf",
        ImageStorageType::Stock => "stock",
        ImageStorageType::IconName => "icon-name",
        ImageStorageType::Gicon => "gicon",
        _ => "other",
    }
}

fn dump(tooltip: &Tooltip, custom: &OwnedWidget) -> String {
    let label = tooltip.label();
    let image = tooltip.image();
    let held = tooltip
        .custom()
        .is_some_and(|held| held.shares_object_with(custom));
    let custom = custom.widget_state();
    let parent = match (custom.container_parent(), held) {
        (Some(_), true) => "box",
        (Some(_), false) => "other",
        (None, _) => "none",
    };
    format!(
        "lab={}:{} img={}:{} cus={parent}:{}",
        label.text(),
        u8::from(label.widget().is_visible()),
        storage(image.storage_type()),
        u8::from(image.widget().is_visible()),
        u8::from(custom.is_visible()),
    )
}

#[test]
fn tooltip_setters_update_the_body_in_every_life_state_and_refuse_after_destroy_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tooltip setters");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let custom = OwnedWidget::new(Label::new("custom"));
        for (state, phase) in [
            ("fresh", Phase::Unrealized),
            ("mapped", Phase::Mapped),
            ("hidden", Phase::Hidden),
        ] {
            let tooltip = Tooltip::new();
            let placed = scene.place(&OwnedWidget::new(tooltip.clone()), phase);
            rows.check("tip", state, "initial", dump(&tooltip, &custom));
            if state == "fresh" {
                let (name, size) = tooltip.image().get_icon_name();
                let name = name.map_or("null".to_owned(), |name| name.to_string());
                rows.check("tip", state, "initial icon", format!("{name} {}", size.0));
            }
            for (index, step) in STEPS.iter().enumerate() {
                let result = run_step(&tooltip, &custom, index);
                assert!(
                    result.is_ok() || index == 1,
                    "{state} {step}: {result:?} on a live tooltip"
                );
                rows.check("tip", state, step, dump(&tooltip, &custom));
            }
            drop(placed);
        }
        let tooltip = Tooltip::new();
        let placed = scene.place(&OwnedWidget::new(tooltip.clone()), Phase::Destroyed);
        for (index, step) in STEPS.iter().enumerate() {
            let got = match run_step(&tooltip, &custom, index) {
                Err(TooltipError::Destroyed) => DESTROYED,
                Err(_) => "error",
                Ok(()) => "returned",
            };
            rows.check_named("tip", "disposed", step, got, DESTROYED);
        }
        drop(placed);
        sweep.finish();
    });
}

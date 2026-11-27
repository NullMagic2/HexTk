//! Module: hex_toolkit.tests.verify_gtk.k02.status_icon
//! Purpose: Sweep the GtkStatusIcon properties, image sources and untrayed state against GTK
//! 3.24 with no system tray on the display.
//! Created: 2026-11-22
//! Architecture: Each property runs default, set, same and clear steps on a fresh icon made for
//! the scene display, recording the value (image sources with their storage type) and the
//! notify names (probes/status_icon_props.out from V/probes/gtk-k02/status_icon_props.c). The
//! title is a String in HexTk, so an empty title prints as GTK's NULL. GTK realizes its tray
//! plug at construction while HexTk opens no native window until create_tray_window, so the
//! geometry and X11 window rows of the probe are not compared.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::text;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::{GdkLaunchIcon, GdkNativeDisplay};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::status_icon::{StatusIcon, StatusIconStorage};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/status_icon_props.out");
const KEY_FIELDS: usize = 2;
const ICON_ID: &str = "verify-gtk-k02";
const SIDE: u32 = 16;
const CLEAR_PIXEL: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};

struct Ctx {
    icon: StatusIcon,
    pixels: Arc<ImagePixels>,
}

fn storage(icon: &StatusIcon) -> &'static str {
    match icon.get_storage_type() {
        StatusIconStorage::Empty => "empty",
        StatusIconStorage::IconName => "icon-name",
        StatusIconStorage::Pixbuf => "pixbuf",
        StatusIconStorage::Gicon => "gicon",
        StatusIconStorage::Stock => "stock",
    }
}

type Get = fn(&Ctx) -> String;
/// The step: false sets the value, true clears it.
type Set = fn(&Ctx, bool);

fn props() -> Vec<(&'static str, Get, Set)> {
    vec![
        (
            "title",
            |c| text(Some(c.icon.get_title()).filter(|title| !title.is_empty())),
            |c, clear| {
                let _ = c.icon.set_title(if clear { "" } else { "T" });
            },
        ),
        (
            "tooltip-text",
            |c| text(c.icon.get_tooltip_text()),
            |c, clear| {
                let _ = c.icon.set_tooltip_text((!clear).then_some("tip"));
            },
        ),
        (
            "tooltip-markup",
            |c| text(c.icon.get_tooltip_markup()),
            |c, clear| {
                let _ = c.icon.set_tooltip_markup((!clear).then_some("<b>tip</b>"));
            },
        ),
        (
            "has-tooltip",
            |c| c.icon.get_has_tooltip().to_string(),
            |c, clear| {
                let _ = c.icon.set_has_tooltip(!clear);
            },
        ),
        (
            "visible",
            |c| c.icon.get_visible().to_string(),
            |c, clear| {
                let _ = c.icon.set_visible(clear);
            },
        ),
        (
            "icon-name",
            |c| format!("{} {}", storage(&c.icon), text(c.icon.get_icon_name())),
            |c, clear| {
                let _ = if clear {
                    c.icon.set_from_pixbuf(None)
                } else {
                    c.icon.set_from_icon_name("edit-copy")
                };
            },
        ),
        (
            "stock",
            |c| format!("{} {}", storage(&c.icon), text(c.icon.get_stock())),
            |c, clear| {
                let _ = if clear {
                    c.icon.set_from_pixbuf(None)
                } else {
                    c.icon.set_from_stock("gtk-ok")
                };
            },
        ),
        (
            "pixbuf",
            |c| {
                let pixbuf = match c.icon.get_pixbuf() {
                    None => "null",
                    Some(pixels) if Arc::ptr_eq(&pixels, &c.pixels) => "pixbuf",
                    Some(_) => "other",
                };
                format!("{} {pixbuf}", storage(&c.icon))
            },
            |c, clear| {
                let _ = c.icon.set_from_pixbuf((!clear).then(|| c.pixels.clone()));
            },
        ),
        (
            "gicon",
            |c| {
                let gicon = if c.icon.get_gicon().is_some() {
                    "gicon"
                } else {
                    "null"
                };
                format!("{} {gicon}", storage(&c.icon))
            },
            |c, clear| {
                let _ = if clear {
                    c.icon.set_from_pixbuf(None)
                } else {
                    let themed = GdkLaunchIcon::Themed(vec!["edit-paste".to_owned()]);
                    c.icon.set_from_gicon(Rc::new(themed))
                };
            },
        ),
    ]
}

fn display(scene: &Scene) -> GdkNativeDisplay {
    scene
        .runtime()
        .window_environment()
        .native_services()
        .and_then(|services| services.displays.get_default_display())
        .expect("the scene display is open")
}

fn new_icon(scene: &Scene) -> StatusIcon {
    StatusIcon::new_for_display(ICON_ID, &display(scene)).expect("the icon builds")
}

/// Sweeps the named properties on fresh icons.
fn sweep_props(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let dimensions = PixelDimensions::new(SIDE, SIDE).unwrap();
        let pixels = Arc::new(ImagePixels::new(
            CpuSurface::new(dimensions, CLEAR_PIXEL).unwrap(),
            RgbProfile::Srgb,
        ));
        let mut sweep = Sweep::new(title);
        for (name, get, set) in props().into_iter().filter(|(n, _, _)| names.contains(n)) {
            let ctx = Ctx {
                icon: new_icon(&scene),
                pixels: pixels.clone(),
            };
            let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
            let sink = notes.clone();
            ctx.icon
                .connect_notify(move |change| sink.borrow_mut().push(change.name));
            let take = || format!("[{}]", notes.take().join(","));
            let mut rows = vec![("default", format!("{}|[]", get(&ctx)))];
            for (step, clear) in [("set", false), ("same", false), ("clear", true)] {
                set(&ctx, clear);
                rows.push((step, format!("{}|{}", get(&ctx), take())));
            }
            for (step, got) in rows {
                let want = table.want(&format!("{name}|{step}"));
                sweep.check(name, step, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn status_icon_title_tooltip_and_visibility_round_trip_and_notify_like_gtk() {
    sweep_props(
        "status icon text properties",
        &[
            "title",
            "tooltip-text",
            "tooltip-markup",
            "has-tooltip",
            "visible",
        ],
    );
}

#[test]
fn status_icon_image_sources_replace_each_other_and_notify_like_gtk() {
    sweep_props(
        "status icon image sources",
        &["icon-name", "stock", "pixbuf", "gicon"],
    );
}

#[test]
fn untrayed_status_icon_reports_no_embedding_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let icon = new_icon(&scene);
        let default = display(&scene).get_default_screen().identity();
        let orientation = match icon.get_orientation() {
            BoxOrientation::Horizontal => "horizontal",
            BoxOrientation::Vertical => "vertical",
        };
        let screen = if icon.get_screen() == Some(default) {
            "default"
        } else {
            "other"
        };
        let rows = [
            ("embedded", i32::from(icon.is_embedded()).to_string()),
            ("size", icon.get_size().to_string()),
            ("orientation", orientation.to_owned()),
            ("screen", screen.to_owned()),
        ];
        let mut sweep = Sweep::new("untrayed status icon");
        for (name, got) in rows {
            let want = table.want(&format!("state|{name}"));
            sweep.check(name, "untrayed", format!("{got}|[]").as_str(), want);
        }
        sweep.finish();
    });
}

const CONSTRUCTORS: &str = include_str!("probes/status_icon_new.out");
/// A 16x16 transparent PNG beside the tests (probes/gtk-k02/data/icon16.png).
const ICON_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/k02/data/icon16.png"
);
const MISSING_FILE: &str = "/nonexistent/k02.png";

fn source(icon: &StatusIcon) -> String {
    let value = if icon.get_pixbuf().is_some() {
        "pixbuf".to_owned()
    } else if let Some(name) = icon.get_icon_name() {
        name
    } else if let Some(stock) = icon.get_stock() {
        stock
    } else if icon.get_gicon().is_some() {
        "gicon".to_owned()
    } else {
        "null".to_owned()
    };
    format!("{} {value}", storage(icon))
}

#[test]
fn status_icon_constructors_install_their_source_like_gtk() {
    let table = ProbeTable::parse(CONSTRUCTORS, KEY_FIELDS);
    let dimensions = PixelDimensions::new(SIDE, SIDE).unwrap();
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, CLEAR_PIXEL).unwrap(),
        RgbProfile::Srgb,
    ));
    let themed = Rc::new(GdkLaunchIcon::Themed(vec!["edit-paste".to_owned()]));
    let built = [
        ("new", StatusIcon::new(ICON_ID)),
        (
            "new_from_icon_name",
            StatusIcon::new_from_icon_name(ICON_ID, "edit-copy"),
        ),
        (
            "new_from_stock",
            StatusIcon::new_from_stock(ICON_ID, "gtk-ok"),
        ),
        (
            "new_from_pixbuf",
            StatusIcon::new_from_pixbuf(ICON_ID, pixels),
        ),
        (
            "new_from_gicon",
            StatusIcon::new_from_gicon(ICON_ID, themed),
        ),
        (
            "new_from_file png",
            StatusIcon::new_from_file(ICON_ID, std::path::Path::new(ICON_FILE)),
        ),
        (
            "new_from_file missing",
            StatusIcon::new_from_file(ICON_ID, std::path::Path::new(MISSING_FILE)),
        ),
    ];
    let mut sweep = Sweep::new("status icon constructors");
    for (name, icon) in built {
        let got = icon.map_or("error".to_owned(), |icon| source(&icon));
        sweep.check(
            name,
            "new",
            got.as_str(),
            table.want(&format!("new|{name}")),
        );
    }
    sweep.finish();
}

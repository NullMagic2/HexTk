//! Module: hex_toolkit.tests.verify_gtk.k07.image
//! Purpose: Sweep the GtkImage setters and properties (icon name, pixel size, stock, file and a
//! missing file, pixbuf, gicon, icon set, animation, surface, a missing resource, NULL setters,
//! clear, icon-size, use-fallback) through every phase of the image, with the storage type,
//! every property and the notify names of each step, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/image.out (V/probes/gtk-k07/image.c): a fresh image per phase runs the
//! same script. HexTk's destroyed image refuses every write and keeps its last state (terminal
//! destroy); GTK writes into the disposed image, so those rows are named.

use crate::gtk_k07_support::KEY_FIELDS;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{IconSet, IconSize};
use hex_toolkit::image::{
    Image, ImageAnimation, ImageAnimationFrame, ImageGicon, ImagePixels, ImageProperty,
    ImagePropertyValue, ImageResourceProvider, ImageStorageType,
};
use hex_toolkit::png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_object::OwnedWidget;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TABLE: &str = include_str!("probes/image.out");
const WIDTH: u32 = 4;
const HEIGHT: u32 = 3;
const SURFACE_WIDTH: u32 = 5;
const SURFACE_HEIGHT: u32 = 6;
const PIXEL_SIZE: i32 = 32;
const FRAME_NS: u64 = 10_000_000;
const RED: RgbaPixel = RgbaPixel {
    red: u8::MAX,
    green: 0,
    blue: 0,
    alpha: u8::MAX,
};
/// GTK runs every setter on the disposed image; HexTk's destroyed image refuses them all and
/// keeps its initial state with no notify.
const DESTROYED_REFUSED: &str = "destroyed";

struct NoResources;

impl ImageResourceProvider for NoResources {
    fn open(&self, _resource: &str) -> io::Result<Box<dyn Read>> {
        Err(io::Error::from(io::ErrorKind::NotFound))
    }
}

fn pixels(width: u32, height: u32) -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(width, height).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, RED).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn png_file() -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gtk-k07-image");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("image-k07.png");
    let samples = vec![RED; (WIDTH * HEIGHT) as usize];
    let dimensions = PixelDimensions::new(WIDTH, HEIGHT).unwrap();
    let bytes = encode_png_rgba(
        dimensions,
        &samples,
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap()
    .into_bytes();
    std::fs::write(&path, bytes).unwrap();
    path
}

fn storage(value: ImageStorageType) -> i32 {
    match value {
        ImageStorageType::Empty => 0,
        ImageStorageType::Pixels => 1,
        ImageStorageType::Stock => 2,
        ImageStorageType::IconSet => 3,
        ImageStorageType::Animation => 4,
        ImageStorageType::IconName => 5,
        ImageStorageType::Gicon => 6,
        ImageStorageType::Surface => 7,
    }
}

fn text(image: &Image, property: ImageProperty) -> String {
    match image.property(property) {
        ImagePropertyValue::Text(value) => value.map_or("null".to_owned(), |v| v.to_string()),
        ImagePropertyValue::File(value) => value.map_or("null".to_owned(), |path| {
            path.file_name().unwrap().to_string_lossy().into_owned()
        }),
        ImagePropertyValue::Pixels(value) | ImagePropertyValue::Surface(value) => {
            if value.is_some() { "set" } else { "null" }.to_owned()
        }
        ImagePropertyValue::Animation(value) => {
            if value.is_some() { "set" } else { "null" }.to_owned()
        }
        ImagePropertyValue::Gicon(value) => if value.is_some() { "set" } else { "null" }.to_owned(),
        ImagePropertyValue::IconSize(size) => size.0.to_string(),
        ImagePropertyValue::Integer(value) => value.to_string(),
        ImagePropertyValue::Storage(value) => storage(value).to_string(),
        ImagePropertyValue::Bool(value) => value.to_string(),
        ImagePropertyValue::IconSet(value) => {
            if value.is_some() { "set" } else { "null" }.to_owned()
        }
    }
}

fn state(image: &Image, notes: &Notes) -> String {
    use ImageProperty as P;
    format!(
        "storage={} icon={} stock={} file={} resource={} size={} pixel={} fallback={} pixbuf={} gicon={} anim={} notes={}",
        text(image, P::StorageType),
        text(image, P::IconName),
        text(image, P::Stock),
        text(image, P::File),
        text(image, P::Resource),
        text(image, P::IconSize),
        text(image, P::PixelSize),
        text(image, P::UseFallback),
        text(image, P::Pixels),
        text(image, P::Gicon),
        text(image, P::Animation),
        notes.take()
    )
}

type Step = (&'static str, Box<dyn Fn(&Image)>);

fn script() -> Vec<Step> {
    let png = png_file();
    let missing = png.with_file_name("image-k07-missing.png");
    let pb = pixels(WIDTH, HEIGHT);
    let set = IconSet::new_from_pixbuf(pb.clone());
    let frame = ImageAnimationFrame {
        pixels: pb.clone(),
        duration_ns: FRAME_NS,
    };
    let animation = Arc::new(ImageAnimation::new(vec![frame], true).unwrap());
    let themed = Arc::new(ImageGicon::Themed(Arc::from(vec![Arc::from("edit-paste")])));
    let surface_pixels = pixels(SURFACE_WIDTH, SURFACE_HEIGHT);
    let options = PngDecodeOptions::pixbuf();
    let icon = |name: &'static str| -> Box<dyn Fn(&Image)> {
        Box::new(move |i: &Image| {
            let _ = i.set_from_icon_name(Some(name), IconSize::BUTTON);
        })
    };
    vec![
        ("icon_name", icon("edit-copy")),
        ("icon_name same", icon("edit-copy")),
        (
            "pixel_size",
            Box::new(|i| drop(i.set_pixel_size(PIXEL_SIZE))),
        ),
        (
            "pixel_size same",
            Box::new(|i| drop(i.set_pixel_size(PIXEL_SIZE))),
        ),
        ("pixel_size reset", Box::new(|i| drop(i.set_pixel_size(-1)))),
        (
            "stock",
            Box::new(|i| drop(i.set_from_stock(Some("gtk-ok"), IconSize::MENU))),
        ),
        (
            "file",
            Box::new(move |i| drop(i.set_from_file(Some(&png), options))),
        ),
        (
            "file missing",
            Box::new(move |i| drop(i.set_from_file(Some(&missing), options))),
        ),
        (
            "pixbuf",
            Box::new(move |i| drop(i.set_from_pixbuf(Some(pb.clone())))),
        ),
        (
            "gicon",
            Box::new(move |i| drop(i.set_from_gicon(Some(themed.clone()), IconSize::DIALOG))),
        ),
        (
            "icon_set",
            Box::new(move |i| {
                drop(i.set_from_icon_set(Some(set.clone()), IconSize::DRAG_AND_DROP))
            }),
        ),
        (
            "animation",
            Box::new(move |i| drop(i.set_from_animation(Some(animation.clone())))),
        ),
        (
            "surface",
            Box::new(move |i| {
                let surface = surface_pixels.surface().clone();
                drop(i.set_from_surface(surface, RgbProfile::Srgb));
            }),
        ),
        (
            "resource missing",
            Box::new(move |i| {
                drop(i.set_from_resource(Some("/org/k07/missing.png"), &NoResources, options))
            }),
        ),
        (
            "icon_name null",
            Box::new(|i| drop(i.set_from_icon_name(None, IconSize::MENU))),
        ),
        ("clear", Box::new(|i| drop(i.clear()))),
        ("clear again", Box::new(|i| drop(i.clear()))),
        (
            "icon-size property",
            Box::new(|i| {
                let size = ImagePropertyValue::IconSize(IconSize::DIALOG);
                drop(i.set_property(ImageProperty::IconSize, size));
            }),
        ),
        (
            "icon-size same",
            Box::new(|i| {
                let size = ImagePropertyValue::IconSize(IconSize::DIALOG);
                drop(i.set_property(ImageProperty::IconSize, size));
            }),
        ),
        (
            "use-fallback",
            Box::new(|i| {
                drop(i.set_property(ImageProperty::UseFallback, ImagePropertyValue::Bool(true)))
            }),
        ),
        (
            "use-fallback same",
            Box::new(|i| {
                drop(i.set_property(ImageProperty::UseFallback, ImagePropertyValue::Bool(true)))
            }),
        ),
        (
            "icon-name property",
            Box::new(|i| {
                let name = ImagePropertyValue::Text(Some(Arc::from("edit-cut")));
                drop(i.set_property(ImageProperty::IconName, name));
            }),
        ),
        ("pixbuf null", Box::new(|i| drop(i.set_from_pixbuf(None)))),
    ]
}

fn sweep_phases(phases: &[Phase]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("Image setters");
    for &phase in phases {
        let image = Image::new();
        let owned = OwnedWidget::new(image.clone());
        let _placed = scene.place(&owned, phase);
        let notes = Notes::watch(&image.widget());
        let initial = state(&image, &notes);
        sweep.check(
            "initial",
            phase.label(),
            initial.clone(),
            table.want(&format!("initial|{}", phase.label())).to_owned(),
        );
        for (step, run) in script() {
            run(&image);
            let got = state(&image, &notes);
            let want = if phase == Phase::Destroyed {
                assert!(table.values(&format!("{step}|{DESTROYED_REFUSED}")).len() == 1);
                initial.clone()
            } else {
                table.want(&format!("{step}|{}", phase.label())).to_owned()
            };
            sweep.check(step, phase.label(), got, want);
        }
    }
    sweep.finish();
}

#[test]
fn image_setters_notify_like_gtk_unrealized() {
    sweep_phases(&[Phase::Unrealized]);
}

#[test]
fn image_setters_notify_like_gtk_mapped_and_hidden() {
    sweep_phases(&[Phase::Mapped, Phase::Hidden]);
}

#[test]
fn destroyed_image_refuses_every_setter() {
    sweep_phases(&[Phase::Destroyed]);
}

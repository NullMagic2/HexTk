//! Module: hex_toolkit.tests.verify_gtk.r06.imagector
//! Purpose: Check the GtkImage constructors against GTK 3.24 with valid, missing, empty and
//! odd-size arguments, each image then placed in every phase (unrealized, mapped, hidden,
//! destroyed) and read back through every property.
//! Created: 2026-11-28
//! Architecture: probes/imagector.out (V/probes/gtk2-r06/imagector.c). A NULL surface or
//! animation has no Rust form (the constructors take values), so those GTK rows (empty image,
//! and NULL with a critical) are not built; HexTk's empty-argument constructors are the
//! Option ones (pixbuf, gicon, icon set, stock).

use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{IconSet, IconSize};
use hex_toolkit::image::{
    Image, ImageAnimation, ImageAnimationFrame, ImageError, ImageGicon, ImageIconProvider,
    ImageIconRequest, ImagePixels, ImageProperty, ImagePropertyValue, ImageResourceProvider,
    ImageStorageType,
};
use hex_toolkit::png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_object::OwnedWidget;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/imagector.out");
const WIDTH: u32 = 4;
const HEIGHT: u32 = 3;
const FRAME_NS: u64 = 10_000_000;
const RED: RgbaPixel = RgbaPixel {
    red: u8::MAX,
    green: 0,
    blue: 0,
    alpha: u8::MAX,
};

struct NoResources;

impl ImageResourceProvider for NoResources {
    fn open(&self, _resource: &str) -> io::Result<Box<dyn Read>> {
        Err(io::Error::from(io::ErrorKind::NotFound))
    }
}

struct NoIcons;

impl ImageIconProvider for NoIcons {
    fn load(&self, _request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        Ok(None)
    }
}

fn pixels(width: u32, height: u32) -> Arc<ImagePixels> {
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(width, height).unwrap(), RED).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn png_file() -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gtk2-r06-image");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("image-r06.png");
    let samples = vec![RED; (WIDTH * HEIGHT) as usize];
    let bytes = encode_png_rgba(
        PixelDimensions::new(WIDTH, HEIGHT).unwrap(),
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

fn state(image: &Image) -> String {
    use ImageProperty as P;
    format!(
        "storage={} icon={} stock={} file={} resource={} size={} pixel={} fallback={} pixbuf={} gicon={} anim={}",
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
    )
}

type Constructor = Box<dyn Fn() -> Result<Image, ImageError>>;

fn constructors() -> Vec<(&'static str, Constructor)> {
    let png = png_file();
    let missing = png.with_file_name("image-r06-missing.png");
    let options = PngDecodeOptions::pixbuf();
    let pb = pixels(WIDTH, HEIGHT);
    let set = IconSet::new_from_pixbuf(pb.clone());
    let themed = Arc::new(ImageGicon::Themed(Arc::from(vec![Arc::from("edit-paste")])));
    let animation = Arc::new(
        ImageAnimation::new(
            vec![ImageAnimationFrame {
                pixels: pb.clone(),
                duration_ns: FRAME_NS,
            }],
            true,
        )
        .unwrap(),
    );
    let icons = || -> Rc<dyn ImageIconProvider> { Rc::new(NoIcons) };
    let (t1, t2) = (themed.clone(), themed);
    vec![
        (
            "new_from_file",
            Box::new(move || Image::new_from_file(&png, options)),
        ),
        (
            "new_from_file missing",
            Box::new(move || Image::new_from_file(&missing, options)),
        ),
        (
            "new_from_resource missing",
            Box::new(move || Image::new_from_resource("/k07/missing.png", &NoResources, options)),
        ),
        (
            "new_from_pixbuf",
            Box::new(move || Ok(Image::new_from_pixbuf(Some(pb.clone())))),
        ),
        (
            "new_from_pixbuf null",
            Box::new(|| Ok(Image::new_from_pixbuf(None))),
        ),
        (
            "new_from_gicon",
            Box::new(move || {
                Image::new_from_gicon(Some(t1.clone()), IconSize::DIALOG, Some(icons()))
            }),
        ),
        (
            "new_from_gicon size 100",
            Box::new(move || Image::new_from_gicon(Some(t2.clone()), IconSize(100), Some(icons()))),
        ),
        (
            "new_from_icon_set",
            Box::new(move || {
                Image::new_from_icon_set(Some(set.clone()), IconSize::MENU, Some(icons()))
            }),
        ),
        (
            "new_from_icon_set null",
            Box::new(move || Image::new_from_icon_set(None, IconSize::MENU, Some(icons()))),
        ),
        (
            "new_from_stock",
            Box::new(move || Image::new_from_stock(Some("gtk-ok"), IconSize::BUTTON, icons())),
        ),
        (
            "new_from_stock null",
            Box::new(move || Image::new_from_stock(None, IconSize::BUTTON, icons())),
        ),
        (
            "new_from_surface",
            Box::new(|| {
                let surface = pixels(5, 6).surface().clone();
                Ok(Image::new_from_surface(surface, RgbProfile::Srgb))
            }),
        ),
        (
            "new_from_animation",
            Box::new(move || Image::new_from_animation(animation.clone())),
        ),
        (
            "new_from_stock size -5",
            Box::new(move || Image::new_from_stock(Some("gtk-ok"), IconSize(-5), icons())),
        ),
    ]
}

#[test]
fn constructed_images_keep_their_content_in_every_phase_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("Image constructors");
    for (name, construct) in constructors() {
        for phase in Phase::ALL {
            let key = format!("{name}|{}", phase.label());
            let want = table.want(&key).to_owned();
            let image = match construct() {
                Ok(image) => image,
                Err(error) => {
                    sweep.check(&key, "constructed", format!("error {error:?}"), want);
                    continue;
                }
            };
            let owned = OwnedWidget::new(image.clone());
            let _placed = scene.place(&owned, phase);
            sweep.check(&key, "state", state(&image), want);
        }
    }
    sweep.finish();
}

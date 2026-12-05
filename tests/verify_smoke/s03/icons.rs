//! Module: hex_toolkit.tests.verify_smoke.s03.icons
//! Purpose: Smoke Image, IconFactory, IconSet, IconSource, StockItem, IconTheme and IconInfo.
//! Created: 2026-11-16
//! Architecture: Raster content is a small solid fixture surface; named and stock images use a
//! test icon provider that answers every request with that surface. Icon themes search only an
//! empty directory below Cargo's per-target temporary directory plus builtin icons, so no
//! system theme is scanned. Images run the shared offscreen host lifecycle.

use crate::fixture::{OffscreenHost, on_scenario_stack, pump_until};
use hex_toolkit::MainContext;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{
    IconDirection, IconFactories, IconFactory, IconRenderServices, IconSet, IconSize, IconSizes,
    IconSource, IconState, StockItem,
};
use hex_toolkit::icon_theme::{
    DEFAULT_ICON_RESOURCE_PATH, IconInfo, IconLookupFlags, IconTheme, IconThemeError,
    IconThemeRegistry,
};
use hex_toolkit::image::{
    IMAGE_DEFAULT_PIXEL_SIZE, Image, ImageAnimation, ImageAnimationFrame, ImageError, ImageGicon,
    ImageIconProvider, ImageIconRequest, ImagePixels, ImageProperty, ImagePropertyValue,
    ImageResourceProvider, ImageStorageType,
};
use hex_toolkit::png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba};
use hex_toolkit::settings::SettingsRegistry;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const ICON_SIDE: u32 = 16;
const PIXEL_SIZE: i32 = 24;
const FRAME_NS: u64 = 1_000_000;
const ICON_NAME: &str = "smoke-icon";
const STOCK_ID: &str = "smoke-stock";
const RESOURCE_PATH: &str = "/org/smoke/icon.png";
const RED: RgbaPixel = RgbaPixel {
    red: u8::MAX,
    green: 0,
    blue: 0,
    alpha: u8::MAX,
};

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, RED).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn png_bytes() -> Vec<u8> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let samples = vec![RED; (ICON_SIDE * ICON_SIDE) as usize];
    encode_png_rgba(
        dimensions,
        &samples,
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap()
    .into_bytes()
}

fn scratch_dir(name: &str) -> PathBuf {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// Answers every icon request with the fixture surface and records the requested names.
#[derive(Default)]
struct SolidIcons(RefCell<Vec<String>>);

impl ImageIconProvider for SolidIcons {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.0.borrow_mut().push(format!("{:?}", request.icon));
        Ok(Some(pixels()))
    }
}

struct PngResources;

impl ImageResourceProvider for PngResources {
    fn open(&self, resource: &str) -> std::io::Result<Box<dyn Read>> {
        if resource == RESOURCE_PATH {
            Ok(Box::new(Cursor::new(png_bytes())))
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
}

fn icon_provider(provider: &Rc<SolidIcons>) -> Rc<dyn ImageIconProvider> {
    provider.clone()
}

fn image_log(image: &Image) -> Rc<RefCell<Vec<ImageProperty>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    image.connect_property_notify(move |change| sink.borrow_mut().push(change.property));
    log
}

fn count(log: &Rc<RefCell<Vec<ImageProperty>>>, property: ImageProperty) -> usize {
    log.borrow()
        .iter()
        .filter(|seen| **seen == property)
        .count()
}

#[test]
fn image_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let image = Image::new();
        assert_eq!(image.storage_type(), ImageStorageType::Empty);
        assert_eq!(image.pixel_size(), IMAGE_DEFAULT_PIXEL_SIZE);
        assert!(image.get_pixbuf().is_none() && image.get_animation().is_none());
        assert_eq!(image.get_icon_name(), (None, IconSize::BUTTON));
        assert!(image.get_stock().0.is_none() && image.get_gicon().0.is_none());
        assert!(image.get_icon_set().0.is_none());
        assert!(image.file().is_none() && image.resource().is_none());
        assert!(matches!(
            image.property(ImageProperty::UseFallback),
            ImagePropertyValue::Bool(false)
        ));
        assert!(matches!(
            image.property(ImageProperty::IconSize),
            ImagePropertyValue::IconSize(IconSize::BUTTON)
        ));

        let log = image_log(&image);
        for _ in 0..2 {
            image.set_pixel_size(PIXEL_SIZE).unwrap();
            image.set_use_fallback(true).unwrap();
            image.set_icon_size(IconSize::DIALOG).unwrap();
        }
        assert_eq!(image.pixel_size(), PIXEL_SIZE);
        assert_eq!(count(&log, ImageProperty::PixelSize), 1);
        assert_eq!(count(&log, ImageProperty::UseFallback), 1);
        assert_eq!(count(&log, ImageProperty::IconSize), 1);
        assert!(image.set_pixel_size(IMAGE_DEFAULT_PIXEL_SIZE - 1).is_err());
        assert!(image.set_icon_size(IconSize(-1)).is_err());

        log.borrow_mut().clear();
        let raster = pixels();
        image.set_from_pixbuf(Some(raster.clone())).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Pixels);
        assert!(
            image
                .get_pixbuf()
                .is_some_and(|got| Arc::ptr_eq(&got, &raster))
        );
        assert_eq!(count(&log, ImageProperty::Pixels), 1);
        // gtk_image_reset notifies storage-type only for a non-empty image (k07 probe image.c).
        assert_eq!(count(&log, ImageProperty::StorageType), 0);
        assert!(matches!(
            image.property(ImageProperty::StorageType),
            ImagePropertyValue::Storage(ImageStorageType::Pixels)
        ));
        image
            .set_property(
                ImageProperty::PixelSize,
                ImagePropertyValue::Integer(PIXEL_SIZE + 1),
            )
            .unwrap();
        assert_eq!(image.pixel_size(), PIXEL_SIZE + 1);
        assert!(
            image
                .set_property(ImageProperty::PixelSize, ImagePropertyValue::Bool(true))
                .is_err()
        );
        image.set_from_pixbuf(None).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Empty);
        image.set_from_pixbuf(Some(raster)).unwrap();

        OffscreenHost::cycle(&OwnedWidget::new(image.clone()));
        assert_eq!(image.storage_type(), ImageStorageType::Pixels);
    });
}

#[test]
fn image_constructors_and_setters_for_each_source() {
    on_scenario_stack(|| {
        let provider: Rc<SolidIcons> = Rc::new(SolidIcons::default());
        let named =
            Image::new_from_icon_name(Some(ICON_NAME), IconSize::MENU, provider.clone()).unwrap();
        assert_eq!(named.storage_type(), ImageStorageType::IconName);
        assert_eq!(
            named.get_icon_name(),
            (Some(Arc::from(ICON_NAME)), IconSize::MENU)
        );
        assert!(matches!(
            named.property(ImageProperty::IconName),
            ImagePropertyValue::Text(Some(name)) if &*name == ICON_NAME
        ));
        let unnamed = Image::new_from_icon_name(None, IconSize::MENU, provider.clone()).unwrap();
        assert_eq!(unnamed.storage_type(), ImageStorageType::Empty);
        let stock =
            Image::new_from_stock(Some(STOCK_ID), IconSize::BUTTON, provider.clone()).unwrap();
        assert_eq!(stock.storage_type(), ImageStorageType::Stock);
        assert_eq!(stock.get_stock().0.as_deref(), Some(STOCK_ID));
        let themed = Arc::new(ImageGicon::Themed(Arc::from([Arc::from(ICON_NAME)])));
        let gicon = Image::new_from_gicon(
            Some(themed.clone()),
            IconSize::DIALOG,
            Some(icon_provider(&provider)),
        )
        .unwrap();
        assert_eq!(gicon.storage_type(), ImageStorageType::Gicon);
        assert_eq!(gicon.get_gicon(), (Some(themed), IconSize::DIALOG));
        let set = IconSet::new_from_pixbuf(pixels());
        let from_set = Image::new_from_icon_set(Some(set), IconSize::MENU, None).unwrap();
        assert_eq!(from_set.storage_type(), ImageStorageType::IconSet);
        assert!(from_set.get_icon_set().0.is_some());
        assert_eq!(from_set.get_icon_set().1, IconSize::MENU);

        let frames = vec![
            ImageAnimationFrame {
                pixels: pixels(),
                duration_ns: FRAME_NS,
            };
            2
        ];
        let animation = Arc::new(ImageAnimation::new(frames, true).unwrap());
        // GTK accepts a GdkPixbufSimpleAnim without frames (probe gtk3-s03 icons3).
        let empty = ImageAnimation::new(Vec::new(), false).expect("no frames");
        assert!(empty.frame_at(0).is_none(), "no frame to show");
        let animated = Image::new_from_animation(animation.clone()).unwrap();
        assert_eq!(animated.storage_type(), ImageStorageType::Animation);
        assert!(
            animated
                .get_animation()
                .is_some_and(|got| Arc::ptr_eq(&got, &animation))
        );

        let directory = scratch_dir("smoke-s03-image");
        let path = directory.join("icon.png");
        std::fs::write(&path, png_bytes()).unwrap();
        let from_file = Image::new_from_file(&path, PngDecodeOptions::pixbuf()).unwrap();
        assert_eq!(from_file.storage_type(), ImageStorageType::Pixels);
        assert_eq!(from_file.file().as_deref(), Some(path.as_path()));
        let missing =
            Image::new_from_file(directory.join("missing.png"), PngDecodeOptions::pixbuf())
                .unwrap();
        assert_eq!(
            missing.get_icon_name().0.as_deref(),
            Some("image-missing"),
            "a failed load shows image-missing"
        );
        assert!(missing.take_runtime_error().is_some());
        let from_resource =
            Image::new_from_resource(RESOURCE_PATH, &PngResources, PngDecodeOptions::pixbuf())
                .unwrap();
        assert_eq!(from_resource.resource().as_deref(), Some(RESOURCE_PATH));
        let surface =
            CpuSurface::new(PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap(), RED).unwrap();
        let from_surface = Image::new_from_surface(surface.clone(), RgbProfile::Srgb);
        assert_eq!(from_surface.storage_type(), ImageStorageType::Surface);
        assert!(Image::new_from_pixbuf(None).get_pixbuf().is_none());
        assert!(
            Image::new_from_pixbuf(Some(pixels()))
                .get_pixbuf()
                .is_some()
        );

        let image = Image::new();
        image
            .set_icon_provider(Some(icon_provider(&provider)))
            .unwrap();
        image
            .set_from_icon_name(Some(ICON_NAME), IconSize::MENU)
            .unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::IconName);
        assert!(
            image
                .set_from_icon_name(Some("bad\0name"), IconSize::MENU)
                .is_err()
        );
        image
            .set_from_stock(Some(STOCK_ID), IconSize::MENU)
            .unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Stock);
        image.set_from_gicon(None, IconSize::MENU).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Empty);
        image
            .set_from_icon_set(Some(IconSet::new_from_pixbuf(pixels())), IconSize::MENU)
            .unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::IconSet);
        image.set_from_animation(Some(animation)).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Animation);
        image
            .set_from_file(Some(&path), PngDecodeOptions::pixbuf())
            .unwrap();
        assert!(matches!(
            image.property(ImageProperty::File),
            ImagePropertyValue::File(Some(file)) if file == path
        ));
        image
            .set_from_resource(
                Some(RESOURCE_PATH),
                &PngResources,
                PngDecodeOptions::pixbuf(),
            )
            .unwrap();
        assert!(matches!(
            image.property(ImageProperty::Resource),
            ImagePropertyValue::Text(Some(resource)) if &*resource == RESOURCE_PATH
        ));
        image.set_from_surface(surface, RgbProfile::Srgb).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Surface);
        assert!(matches!(
            image.property(ImageProperty::Surface),
            ImagePropertyValue::Surface(Some(_))
        ));
        image
            .set_property(
                ImageProperty::IconName,
                ImagePropertyValue::Text(Some(Arc::from(ICON_NAME))),
            )
            .unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::IconName);
        image.clear().unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Empty);

        OffscreenHost::cycle(&OwnedWidget::new(named.clone()));
        assert!(
            !provider.0.borrow().is_empty(),
            "the named image loads through its provider"
        );
        assert_eq!(named.storage_type(), ImageStorageType::IconName);
    });
}

#[test]
fn icon_source_defaults_and_round_trips() {
    let mut source = IconSource::new();
    assert_eq!(source.get_direction(), IconDirection::None);
    assert_eq!(source.get_state(), IconState::Normal);
    assert_eq!(source.get_size(), IconSize::INVALID);
    assert!(source.get_direction_wildcarded());
    assert!(source.get_state_wildcarded());
    assert!(source.get_size_wildcarded());
    assert!(source.get_filename().is_none());
    assert!(source.get_icon_name().is_none());
    assert!(source.get_pixbuf().is_none());

    source.set_direction(IconDirection::RightToLeft);
    source.set_state(IconState::Insensitive);
    source.set_size(IconSize::MENU);
    source.set_direction_wildcarded(false);
    source.set_state_wildcarded(false);
    source.set_size_wildcarded(false);
    assert_eq!(source.get_direction(), IconDirection::RightToLeft);
    assert_eq!(source.get_state(), IconState::Insensitive);
    assert_eq!(source.get_size(), IconSize::MENU);
    assert!(!source.get_direction_wildcarded());
    assert!(!source.get_state_wildcarded());
    assert!(!source.get_size_wildcarded());

    source.set_icon_name(Some(ICON_NAME)).unwrap();
    assert_eq!(source.get_icon_name(), Some(ICON_NAME));
    assert!(source.set_icon_name(Some("bad\0")).is_err());
    let absolute = scratch_dir("smoke-s03-source").join("icon.png");
    source.set_filename(Some(&absolute)).unwrap();
    assert_eq!(source.get_filename(), Some(absolute.as_path()));
    assert!(
        source.get_icon_name().is_none(),
        "a new image replaces the name"
    );
    assert!(
        source
            .set_filename(Some(std::path::Path::new("relative.png")))
            .is_err(),
        "GTK requires absolute filenames"
    );
    let raster = pixels();
    source.set_pixbuf(Some(raster.clone()));
    assert!(
        source
            .get_pixbuf()
            .is_some_and(|got| Arc::ptr_eq(got, &raster))
    );
    assert!(source.get_filename().is_none());
    let copy = source.copy();
    assert_eq!(copy.get_state(), IconState::Insensitive);
    assert!(copy.get_pixbuf().is_some());
    copy.free();
    source.set_pixbuf(None);
    assert!(source.get_pixbuf().is_none());
}

#[test]
fn icon_set_sources_sizes_and_rendering() {
    on_scenario_stack(|| {
        let empty = IconSet::new();
        assert!(empty.sources().is_empty());
        assert!(
            empty.add_source(&IconSource::new()).is_err(),
            "an empty source is refused"
        );
        let set = IconSet::new_from_pixbuf(pixels());
        assert_eq!(set.sources().len(), 1);
        let sizes = IconSizes::new();
        assert_eq!(
            set.get_sizes(&sizes),
            sizes.all_sizes(),
            "a wildcarded source covers every size"
        );
        let mut sized = IconSource::new();
        sized.set_pixbuf(Some(pixels()));
        sized.set_size(IconSize::MENU);
        sized.set_size_wildcarded(false);
        let only_menu = IconSet::new();
        only_menu.add_source(&sized).unwrap();
        assert_eq!(only_menu.get_sizes(&sizes), [IconSize::MENU]);

        let copy = set.copy();
        copy.add_source(&sized).unwrap();
        assert_eq!(copy.sources().len(), 2);
        assert_eq!(set.sources().len(), 1, "copies own their sources");
        let shared = set.r#ref();
        shared.add_source(&sized).unwrap();
        assert_eq!(set.sources().len(), 2, "references share sources");
        shared.unref();

        let image = Image::new();
        let context = image.widget().get_style_context().unwrap();
        let services = IconRenderServices::new(&sizes, None);
        let rendered = set
            .render_icon_pixbuf(&context, IconSize::MENU, &services)
            .unwrap();
        let (width, _) = sizes.lookup(IconSize::MENU).unwrap();
        assert_eq!(rendered.dimensions().width(), width as u32);
        let legacy = set
            .render_icon(
                Some(&context),
                IconDirection::None,
                IconState::Normal,
                IconSize::MENU,
                &services,
            )
            .unwrap();
        assert_eq!(legacy.dimensions(), rendered.dimensions());
        let surface = set
            .render_icon_surface(&context, IconSize::MENU, 1, None, &services)
            .unwrap();
        drop(surface);
        assert!(
            set.render_icon_surface(&context, IconSize::MENU, 0, None, &services)
                .is_err(),
            "scale zero is refused"
        );
    });
}

#[test]
fn icon_factory_lookup_and_defaults() {
    let defaults = IconFactories::new();
    let factory = IconFactory::new(&defaults);
    assert!(factory.lookup(STOCK_ID).is_none());
    let set = IconSet::new_from_pixbuf(pixels());
    factory.add(STOCK_ID, &set).unwrap();
    assert!(factory.add("bad\0id", &set).is_err());
    assert!(factory.lookup(STOCK_ID).is_some());
    assert!(
        defaults.lookup_default(STOCK_ID).is_none(),
        "not a default yet"
    );
    assert!(defaults.list_ids().iter().any(|id| id == STOCK_ID));

    factory.add_default(&defaults);
    assert!(defaults.lookup_default(STOCK_ID).is_some());
    let newer = IconFactory::new(&defaults);
    newer.add(STOCK_ID, &IconSet::new()).unwrap();
    newer.add_default(&defaults);
    assert!(
        defaults
            .lookup_default(STOCK_ID)
            .is_some_and(|found| found.sources().is_empty()),
        "the newest default factory wins"
    );
    assert!(newer.remove_default(&defaults));
    assert!(!newer.remove_default(&defaults), "removed once");
    assert!(
        defaults
            .lookup_default(STOCK_ID)
            .is_some_and(|found| !found.sources().is_empty())
    );
    assert!(factory.remove_default(&defaults));
    assert!(defaults.lookup_default(STOCK_ID).is_none());
}

#[test]
fn stock_item_copy_and_free() {
    let item = StockItem {
        stock_id: STOCK_ID.to_owned(),
        label: Some("_Smoke".to_owned()),
        modifier: 0,
        keyval: 0,
        translation_domain: None,
    };
    let copy = item.copy();
    assert_eq!(copy, item);
    copy.free();
    assert_eq!(item.label.as_deref(), Some("_Smoke"));
}

#[test]
fn icon_theme_search_path_builtin_icons_and_lookup() {
    let directory = scratch_dir("smoke-s03-icon-theme");
    let theme = IconTheme::new();
    theme
        .set_search_path(std::slice::from_ref(&directory))
        .unwrap();
    assert_eq!(theme.get_search_path(), [directory.clone()]);
    let extra = directory.join("extra");
    theme.append_search_path(&extra).unwrap();
    theme.prepend_search_path(&extra).unwrap();
    assert_eq!(theme.get_search_path().len(), 3);
    assert_eq!(theme.get_search_path()[0], extra);
    theme
        .set_search_path(std::slice::from_ref(&directory))
        .unwrap();
    assert_eq!(theme.resource_paths(), [DEFAULT_ICON_RESOURCE_PATH]);
    theme.add_resource_path("/org/smoke/icons").unwrap();
    assert!(theme.add_resource_path("relative").is_err());
    assert_eq!(theme.resource_paths().len(), 2);
    theme.set_custom_theme(Some("SmokeTheme")).unwrap();
    assert_eq!(theme.current_theme().as_deref(), Some("SmokeTheme"));
    theme.set_screen(None).unwrap();
    assert!(theme.screen().is_none());

    assert!(!theme.has_icon(ICON_NAME));
    assert!(theme.list_contexts().is_empty());
    assert!(theme.get_example_icon_name().is_none());
    assert!(!theme.rescan_if_needed().unwrap());
    theme
        .add_builtin_icon(ICON_NAME, ICON_SIDE, pixels())
        .unwrap();
    assert!(theme.add_builtin_icon("", ICON_SIDE, pixels()).is_err());
    assert!(theme.has_icon(ICON_NAME));
    assert_eq!(theme.get_icon_sizes(ICON_NAME), [ICON_SIDE as i32]);
    assert!(theme.list_icons(None).iter().all(|name| name != "missing"));

    let builtin = IconLookupFlags {
        allow_builtin: true,
        ..IconLookupFlags::default()
    };
    let info = theme
        .lookup_icon(ICON_NAME, ICON_SIDE, builtin)
        .unwrap()
        .expect("builtin icon is found");
    assert_eq!(info.get_base_size(), ICON_SIDE);
    assert!(
        theme
            .lookup_icon_for_scale(ICON_NAME, ICON_SIDE, 2, builtin)
            .unwrap()
            .is_some()
    );
    assert!(
        theme
            .lookup_icon("absent-icon", ICON_SIDE, builtin)
            .unwrap()
            .is_none()
    );
    assert!(
        theme.lookup_icon(ICON_NAME, 0, builtin).is_err(),
        "size zero"
    );
    let conflicting = IconLookupFlags {
        no_svg: true,
        force_svg: true,
        ..builtin
    };
    assert!(matches!(
        theme.lookup_icon(ICON_NAME, ICON_SIDE, conflicting),
        Err(IconThemeError::InvalidFlags)
    ));
    let chosen = theme
        .choose_icon(&["absent-icon", ICON_NAME], ICON_SIDE, builtin)
        .unwrap();
    assert!(chosen.is_some(), "choose_icon falls through the list");
    assert!(
        theme
            .choose_icon_for_scale(&[ICON_NAME], ICON_SIDE, 1, builtin)
            .unwrap()
            .is_some()
    );
    let themed = ImageGicon::Themed(Arc::from([Arc::from(ICON_NAME)]));
    assert!(
        theme
            .lookup_by_gicon(&themed, ICON_SIDE, builtin)
            .unwrap()
            .is_some()
    );
    assert!(
        theme
            .lookup_by_gicon_for_scale(&themed, ICON_SIDE, 1, builtin)
            .unwrap()
            .is_some()
    );
    let loaded = theme
        .load_icon(ICON_NAME, ICON_SIDE, IconLookupFlags::default())
        .unwrap();
    assert_eq!(loaded.dimensions().width(), ICON_SIDE);
    assert!(
        theme
            .load_icon_for_scale(ICON_NAME, ICON_SIDE, 1, IconLookupFlags::default())
            .is_ok()
    );
    let surface = theme
        .load_surface(ICON_NAME, ICON_SIDE, 1, IconLookupFlags::default())
        .unwrap();
    assert_eq!(surface.scale, 1);
    assert!(matches!(
        theme.load_icon("absent-icon", ICON_SIDE, IconLookupFlags::default()),
        Err(IconThemeError::MissingIcon)
    ));

    let registry = IconThemeRegistry::with_settings(&SettingsRegistry::new());
    let default = registry.get_default();
    default.set_custom_theme(Some("SmokeTheme")).unwrap();
    assert_eq!(
        registry.get_default().current_theme().as_deref(),
        Some("SmokeTheme"),
        "the default theme is shared"
    );
}

#[test]
fn icon_info_for_pixbuf_and_loading() {
    let theme = IconTheme::new();
    theme
        .set_search_path(std::slice::from_ref(&scratch_dir("smoke-s03-icon-info")))
        .unwrap();
    let info = IconInfo::new_for_pixbuf(&theme, pixels());
    assert_eq!(info.get_base_scale(), 1);
    assert!(info.get_filename().is_none());
    assert!(
        info.get_builtin_pixbuf().is_none(),
        "not a builtin theme icon"
    );
    assert!(info.get_attach_points().is_none());
    assert!(info.get_embedded_rect().is_none());
    assert!(info.get_display_name().is_none());
    info.set_raw_coordinates(true);
    assert!(!info.is_symbolic());
    let loaded = info.load_icon().unwrap();
    assert_eq!(loaded.dimensions().width(), ICON_SIDE);
    assert_eq!(info.load_surface().unwrap().scale, 1);
    let copy = info.copy();
    assert_eq!(copy.get_base_scale(), info.get_base_scale());
    copy.free();

    theme
        .add_builtin_icon(ICON_NAME, ICON_SIDE, pixels())
        .unwrap();
    let builtin = IconLookupFlags {
        allow_builtin: true,
        ..IconLookupFlags::default()
    };
    let themed = theme
        .lookup_icon(ICON_NAME, ICON_SIDE, builtin)
        .unwrap()
        .unwrap();
    assert!(themed.get_builtin_pixbuf().is_some());

    let context = MainContext::new();
    let future = info.load_icon_async(&context);
    let result = context
        .wait_future(future, crate::fixture::NATIVE_TIMEOUT)
        .expect("async load finishes");
    let (pixels, symbolic) = result.unwrap();
    assert_eq!(pixels.dimensions().width(), ICON_SIDE);
    assert!(!symbolic);
    let pending = info.load_icon_async(&context);
    assert!(
        pump_until(&context, || true),
        "one iteration delivers a cached load"
    );
    let (finished, _) = info.load_icon_finish(pending).unwrap();
    assert_eq!(finished.dimensions().width(), ICON_SIDE);
    let foreign = copy_future_owner(&theme);
    assert!(matches!(
        info.load_icon_finish(foreign),
        Err(IconThemeError::ForeignResult)
    ));
}

fn copy_future_owner(theme: &IconTheme) -> hex_toolkit::icon_theme::IconLoadFuture {
    IconInfo::new_for_pixbuf(theme, pixels()).load_icon_async(&MainContext::new())
}

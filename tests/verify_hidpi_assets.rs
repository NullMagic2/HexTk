//! Module: hex_toolkit.tests.verify_hidpi_assets
//! Purpose: Verify native-resolution icon requests and stable logical image geometry.
//! Created: 2026-11-25
//! Architecture: Private Xvfb hosts real widgets; explicit icon providers expose raster requests
//! and software drawing checks device pixels without a physical GPU.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use fakes::{FakeSession, FakeX};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{Image, ImageError, ImageIconProvider, ImageIconRequest, ImagePixels};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::{
    EventRuntime, OwnedWidget, Renderer, RgbProfile, ScaleFactor, Window, WindowEnvironment,
    WindowNativeServices,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const LOGICAL_SIDE: u32 = 16;
const STACK_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct RequestedIcons(RefCell<Vec<(u32, u32)>>);

impl ImageIconProvider for RequestedIcons {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.0.borrow_mut().push((request.width, request.height));
        let dimensions = PixelDimensions::new(request.width, request.height)?;
        // Distinct source colors distinguish a new native-resolution request from magnification.
        let color = RgbaPixel {
            red: request.width as u8,
            green: 80,
            blue: 160,
            alpha: u8::MAX,
        };
        Ok(Some(Arc::new(ImagePixels::new(
            CpuSurface::new(dimensions, color)?,
            RgbProfile::Srgb,
        ))))
    }
}

fn scenario(action: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(action)
        .unwrap()
        .join()
    {
        std::panic::resume_unwind(error);
    }
}

fn host(session: &FakeSession, image: &Image) -> Window {
    let environment = WindowEnvironment::new();
    environment.set_native_services(Some(WindowNativeServices {
        displays: session.manager.clone(),
        events: EventRuntime::new(session.context.clone()),
    }));
    let window = Window::with_environment(&environment).unwrap();
    window
        .set_default_size(LOGICAL_SIDE as i32, LOGICAL_SIDE as i32)
        .unwrap();
    image.widget().show().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(image.clone())))
        .unwrap();
    window.widget().show().unwrap();
    assert!(window.take_native_error().is_none());
    window
}

#[test]
fn icon_rasters_follow_exact_scale_without_growing_logical_layout() {
    scenario(|| {
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let provider = Rc::new(RequestedIcons::default());
        let image =
            Image::new_from_icon_name(Some("native-detail"), IconSize::MENU, provider.clone())
                .unwrap();
        image.set_pixel_size(LOGICAL_SIDE as i32).unwrap();
        let window = host(&session, &image);
        let native = window.widget().get_window().unwrap();
        for (n, d) in [(1, 1), (5, 4), (3, 2), (2, 1), (1, 1)] {
            let scale = ScaleFactor::new(n, d).unwrap();
            native.set_scale_factor(scale).unwrap();
            let snapshot = image.prepare_snapshot().unwrap();
            let side = scale.snap_edge(i64::from(LOGICAL_SIDE)).unwrap() as u32;
            assert_eq!(
                snapshot.storage.pixels().unwrap().dimensions(),
                PixelDimensions::new(side, side).unwrap(),
                "request native detail at {n}/{d}"
            );
            assert_eq!(
                snapshot.measure().unwrap().horizontal.natural(),
                LOGICAL_SIDE
            );
            assert_eq!(snapshot.measure().unwrap().vertical.natural(), LOGICAL_SIDE);
            assert!(provider.0.borrow().contains(&(side, side)));
            assert_eq!(
                snapshot
                    .geometry(
                        PixelRect::new(0, 0, LOGICAL_SIDE, LOGICAL_SIDE).unwrap(),
                        PixelRect::new(0, 0, LOGICAL_SIDE, LOGICAL_SIDE).unwrap()
                    )
                    .unwrap()
                    .image
                    .unwrap()
                    .width(),
                LOGICAL_SIDE
            );
            let pixels = Rc::new(RefCell::new(
                CpuSurface::new(
                    PixelDimensions::new(side, side).unwrap(),
                    RgbaPixel::TRANSPARENT,
                )
                .unwrap(),
            ));
            let draw = WidgetDrawContext::new(
                pixels.clone(),
                PixelRect::new(0, 0, LOGICAL_SIDE, LOGICAL_SIDE).unwrap(),
            )
            .with_scale(scale)
            .unwrap()
            .with_renderer(Renderer::software());
            image.widget().draw_checked(&draw).unwrap();
            assert!(image.take_runtime_error().is_none());
            assert_eq!(
                pixels.borrow().pixel(side / 2, side / 2).unwrap().red,
                side as u8
            );
        }
        window.widget().destroy();
    });
}

fn solid(side: u32, red: u8) -> Arc<ImagePixels> {
    Arc::new(ImagePixels::new(
        CpuSurface::new(
            PixelDimensions::new(side, side).unwrap(),
            RgbaPixel {
                red,
                green: 0,
                blue: 0,
                alpha: u8::MAX,
            },
        )
        .unwrap(),
        RgbProfile::Srgb,
    ))
}

#[test]
fn theme_scale_directories_and_theme_changes_refresh_native_icon_pixels() {
    scenario(|| {
        use hex_toolkit::icon_theme::{IconAsset, IconAssetSource, IconDirectory, IconTheme};
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let theme = IconTheme::new();
        for (name, reds) in [("First", [40, 180]), ("Second", [60, 220])] {
            for (integer, red) in [(1, reds[0]), (2, reds[1])] {
                theme
                    .register_asset(IconAsset {
                        theme: name.into(),
                        name: "scale-qualified".into(),
                        directory: IconDirectory::fixed(LOGICAL_SIDE, integer).unwrap(),
                        source: IconAssetSource::Pixels(solid(LOGICAL_SIDE * integer, red)),
                    })
                    .unwrap();
            }
        }
        theme.set_custom_theme(Some("First")).unwrap();
        let image = Image::new_from_icon_name(
            Some("scale-qualified"),
            IconSize::MENU,
            Rc::new(theme.clone()),
        )
        .unwrap();
        let window = host(&session, &image);
        let native = window.widget().get_window().unwrap();
        for (n, d, red) in [(1, 1, 40), (5, 4, 180), (3, 2, 180), (1, 1, 40)] {
            let scale = ScaleFactor::new(n, d).unwrap();
            native.set_scale_factor(scale).unwrap();
            let snapshot = image.prepare_snapshot().unwrap();
            let pixels = snapshot.storage.pixels().unwrap();
            assert_eq!(
                pixels.surface().pixel(0, 0).unwrap().red,
                red,
                "select the scale-qualified asset"
            );
            assert_eq!(
                snapshot.measure().unwrap().horizontal.natural(),
                LOGICAL_SIDE
            );
        }
        native
            .set_scale_factor(ScaleFactor::new(3, 2).unwrap())
            .unwrap();
        theme.set_custom_theme(Some("Second")).unwrap();
        let snapshot = image.prepare_snapshot().unwrap();
        assert_eq!(
            snapshot
                .storage
                .pixels()
                .unwrap()
                .surface()
                .pixel(0, 0)
                .unwrap()
                .red,
            220
        );
        assert_eq!(snapshot.storage.pixels().unwrap().dimensions().width(), 24);
        window.widget().destroy();
    });
}

#[test]
fn icon_sets_refresh_at_native_scale_and_content_replacement_clears_logical_metadata() {
    scenario(|| {
        use hex_toolkit::icon_set::{IconSet, IconSource};
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let provider = Rc::new(RequestedIcons::default());
        let set = IconSet::new();
        let mut source = IconSource::new();
        source.set_icon_name(Some("set-detail")).unwrap();
        set.add_source(&source).unwrap();
        let image =
            Image::new_from_icon_set(Some(set), IconSize::MENU, Some(provider.clone())).unwrap();
        let window = host(&session, &image);
        let native = window.widget().get_window().unwrap();
        for (n, d) in [(5, 4), (3, 2), (2, 1)] {
            let scale = ScaleFactor::new(n, d).unwrap();
            native.set_scale_factor(scale).unwrap();
            let snapshot = image.prepare_snapshot().unwrap();
            assert_eq!(
                snapshot.storage.pixels().unwrap().dimensions().width(),
                scale.snap_edge(i64::from(LOGICAL_SIDE)).unwrap() as u32
            );
            assert_eq!(
                snapshot.measure().unwrap().horizontal.natural(),
                LOGICAL_SIDE
            );
        }
        assert!(provider.0.borrow().contains(&(32, 32)));
        image.set_from_pixels(Some(solid(7, 90))).unwrap();
        assert_eq!(image.measure().unwrap().horizontal.natural(), 7);
        image
            .set_from_icon_name(Some("changed-size"), IconSize::MENU)
            .unwrap();
        image.set_pixel_size(12).unwrap();
        image.prepare_snapshot().unwrap();
        image.set_pixel_size(9).unwrap();
        assert_eq!(image.measure().unwrap().horizontal.natural(), 9);
        assert_eq!(
            image
                .prepare_snapshot()
                .unwrap()
                .storage
                .pixels()
                .unwrap()
                .dimensions()
                .width(),
            18
        );
        window.widget().destroy();
    });
}

struct ColumnIcons;

impl ImageIconProvider for ColumnIcons {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let dimensions = PixelDimensions::new(request.width, request.height)?;
        let mut pixels = CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT)?;
        for y in 0..request.height {
            for x in 0..request.width {
                pixels.set_pixel(
                    x,
                    y,
                    RgbaPixel {
                        red: x as u8,
                        green: 0,
                        blue: 0,
                        alpha: u8::MAX,
                    },
                )?;
            }
        }
        Ok(Some(Arc::new(ImagePixels::new(pixels, RgbProfile::Srgb))))
    }
}

#[test]
fn transformed_and_direct_draws_use_the_whole_native_icon_raster() {
    scenario(|| {
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let image =
            Image::new_from_icon_name(Some("columns"), IconSize::MENU, Rc::new(ColumnIcons))
                .unwrap();
        image.set_pixel_size(LOGICAL_SIDE as i32).unwrap();
        let window = host(&session, &image);
        let scale = ScaleFactor::new(3, 2).unwrap();
        window
            .widget()
            .get_window()
            .unwrap()
            .set_scale_factor(scale)
            .unwrap();
        let side = 24;
        for transformed in [false, true] {
            let pixels = Rc::new(RefCell::new(
                CpuSurface::new(
                    PixelDimensions::new(side, side).unwrap(),
                    RgbaPixel::TRANSPARENT,
                )
                .unwrap(),
            ));
            let draw = WidgetDrawContext::new(
                pixels.clone(),
                PixelRect::new(0, 0, LOGICAL_SIDE, LOGICAL_SIDE).unwrap(),
            )
            .with_scale(scale)
            .unwrap()
            .with_renderer(Renderer::software());
            let draw = if transformed {
                draw.with_transform(hex_toolkit::vector_transform::VectorTransform::IDENTITY)
                    .unwrap()
            } else {
                draw
            };
            image.widget().draw_checked(&draw).unwrap();
            assert!(image.take_runtime_error().is_none());
            for x in [2, 12, 21] {
                assert!(
                    pixels
                        .borrow()
                        .pixel(x, side / 2)
                        .unwrap()
                        .red
                        .abs_diff(x as u8)
                        <= 1,
                    "sample the native raster at device column {x}, transformed={transformed}"
                );
            }
        }
        window.widget().destroy();
    });
}

#[test]
fn fractional_capture_does_not_keep_requesting_another_frame() {
    scenario(|| {
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let image = Image::new_from_icon_name(
            Some("capture"),
            IconSize::MENU,
            Rc::new(RequestedIcons::default()),
        )
        .unwrap();
        let window = host(&session, &image);
        window
            .widget()
            .get_window()
            .unwrap()
            .set_scale_factor(ScaleFactor::new(3, 2).unwrap())
            .unwrap();
        let clock = window.widget().attached_frame_clock().unwrap();
        const DRAIN_FRAMES: usize = 8;
        for _ in 0..DRAIN_FRAMES {
            clock.drive().unwrap();
        }
        let pending = image.widget().pending_frame_request();
        assert!(
            !pending.whole_damage && pending.damage.is_empty(),
            "a capture must consume paint work instead of perpetually requesting more: {pending:?}"
        );
        assert!(image.take_runtime_error().is_none());
        window.widget().destroy();
    });
}

#[derive(Default)]
struct ReentrantIcons(RefCell<Option<hex_toolkit::GdkWindow>>);

impl ImageIconProvider for ReentrantIcons {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if request.width == 20 {
            let window = self.0.borrow_mut().take();
            if let Some(window) = window {
                window
                    .set_scale_factor(ScaleFactor::new(2, 1).unwrap())
                    .unwrap();
            }
        }
        Ok(Some(solid(request.width, request.width as u8)))
    }
}

#[test]
fn a_reentrant_scale_change_cannot_publish_an_obsolete_icon_raster() {
    scenario(|| {
        let server = FakeX::plain();
        let session = FakeSession::open(&server);
        let provider = Rc::new(ReentrantIcons::default());
        let image =
            Image::new_from_icon_name(Some("reentrant"), IconSize::MENU, provider.clone()).unwrap();
        let window = host(&session, &image);
        let native = window.widget().get_window().unwrap();
        native
            .set_scale_factor(ScaleFactor::new(5, 4).unwrap())
            .unwrap();
        provider.0.replace(Some(native));
        let before = image.snapshot();
        assert!(matches!(
            image.prepare_snapshot(),
            Err(ImageError::StaleLoad)
        ));
        assert!(image.is_current_snapshot(&before));
        assert_eq!(
            image
                .prepare_snapshot()
                .unwrap()
                .storage
                .pixels()
                .unwrap()
                .dimensions()
                .width(),
            32
        );
        window.widget().destroy();
    });
}

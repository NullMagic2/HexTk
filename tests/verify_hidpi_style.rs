//! Module: hex_toolkit.tests.verify_hidpi_style
//! Purpose: Verify automatic desktop theme, font and density-qualified CSS asset services.
//! Created: 2026-11-25
//! Architecture: Private Xvfb runtimes host ordinary widget trees; retained contexts expose
//! provider resolution and software image pixels across attachment, scale and theme changes.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use fakes::{FakeX, FakeXOptions};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::{CssImage, CssProvider};
use hex_toolkit::geometry::LogicalRect;
use hex_toolkit::icon_theme::{IconAsset, IconAssetSource, IconDirectory};
use hex_toolkit::image::{ImagePixels, ImageResourceProvider};
use hex_toolkit::settings::SettingValue;
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{
    Label, OwnedWidget, PixelDimensions, RgbProfile, RgbaPixel, ScaleFactor, Window,
    WindowEnvironment,
};
use std::cell::Cell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(10);
const STACK_BYTES: usize = 8 * 1024 * 1024;
const PRIORITY: u32 = 800;
const SIDE: u32 = 16;
const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);
const DENSE_RED: RgbaPixel = RgbaPixel::new(180, 0, 0, 255);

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

struct Scene {
    runtime: ApplicationRuntime,
    initialization: GtkInitialization,
    _server: FakeX,
}

impl Scene {
    fn new() -> Self {
        let server = FakeX::start(FakeXOptions::screen(800, 600, 24));
        let runtime = ApplicationRuntime::default();
        let initialization = GtkInitialization::new(&runtime);
        let mut arguments = vec![
            "verify_hidpi_style".into(),
            "--display".into(),
            server.name(),
        ];
        assert!(
            runtime
                .context()
                .wait_future(initialization.init_check(&mut arguments), DEADLINE)
                .unwrap()
        );
        Self {
            runtime,
            initialization,
            _server: server,
        }
    }

    fn styles(&self) -> StyleEnvironment {
        self.initialization.style_environment()
    }

    fn provider(&self, styles: &StyleEnvironment, css: &str) -> CssProvider {
        let provider = CssProvider::new();
        provider.load_from_data(css, PRIORITY).unwrap();
        styles.add_css_provider_for_screen(
            &self
                .runtime
                .display_manager()
                .get_default_screen()
                .unwrap()
                .identity(),
            &provider,
            PRIORITY,
        );
        provider
    }

    fn window(&self) -> Window {
        Window::with_environment(&self.runtime.window_environment()).unwrap()
    }
}

fn image(context: &StyleContext) -> CssImage {
    context
        .capture()
        .unwrap()
        .computed()
        .background_image
        .unwrap()
        .layers()[0]
        .image
        .clone()
        .unwrap()
}

fn color(context: &StyleContext) -> RgbaPixel {
    context.capture().unwrap().computed().color.to_pixel()
}

fn solid(side: u32, color: RgbaPixel) -> Arc<ImagePixels> {
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(side, side).unwrap(), color).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn first_pixel(image: &CssImage) -> RgbaPixel {
    image
        .rasterize(
            SIDE,
            SIDE,
            LogicalRect {
                x: 0.0,
                y: 0.0,
                width: f64::from(SIDE),
                height: f64::from(SIDE),
            },
        )
        .unwrap()
        .unwrap()
        .surface()
        .pixel(SIDE / 2, SIDE / 2)
        .unwrap()
}

#[test]
fn early_and_dynamic_contexts_follow_runtime_css_without_manual_binding() {
    scenario(|| {
        let scene = Scene::new();
        let provider = scene.provider(&scene.styles(), "window, window label { color: #ff0000; }");
        let early = Label::new("Created before its window");
        let context = early.widget().get_style_context().unwrap();
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        root.pack_start(OwnedWidget::new(early.clone()), false, true, 0)
            .unwrap();
        let window = scene.window();
        window
            .set_child(Some(&OwnedWidget::new(root.clone())))
            .unwrap();
        assert_eq!(
            color(&context),
            RED,
            "retained contexts adopt services before realization"
        );
        assert!(
            context
                .get_style_environment()
                .unwrap()
                .same_environment(&scene.styles())
        );
        let dynamic = Label::new("Added later");
        let dynamic_context = dynamic.widget().get_style_context().unwrap();
        root.pack_start(OwnedWidget::new(dynamic.clone()), false, true, 0)
            .unwrap();
        assert_eq!(color(&dynamic_context), RED);
        provider
            .load_from_data("window, window label { color: #0000ff; }", PRIORITY)
            .unwrap();
        assert_eq!(color(&context), BLUE);
        assert_eq!(color(&dynamic_context), BLUE);
        assert!(early.widget().take_style_error().is_none());
        window.widget().destroy();
    });
}

#[test]
fn reparented_contexts_switch_environments_and_ignore_retired_services() {
    scenario(|| {
        let scene = Scene::new();
        let old_styles = scene.styles();
        let old_provider = scene.provider(&old_styles, "label { color: #ff0000; }");
        let next = WindowEnvironment::new();
        next.set_native_services(scene.runtime.window_environment().native_services());
        scene.provider(&next.style_environment(), "label { color: #0000ff; }");
        let label = Label::new("Moved");
        let first = scene.window();
        let second = Window::with_environment(&next).unwrap();
        first
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        let context = label.widget().get_style_context().unwrap();
        assert_eq!(color(&context), RED);
        first.set_child(None).unwrap();
        second
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        assert_eq!(color(&context), BLUE);
        let count = Rc::new(Cell::new(0));
        let changed = count.clone();
        context.connect_changed(move |_| changed.set(changed.get() + 1));
        old_styles.set_image_resources(None);
        old_provider
            .load_from_data("label { color: #00ff00; }", PRIORITY)
            .unwrap();
        assert_eq!(
            count.get(),
            0,
            "old environment registries must not restyle moved widgets"
        );
        assert_eq!(color(&context), BLUE);
        first.widget().destroy();
        second.widget().destroy();
    });
}

#[test]
fn screen_migration_updates_retained_css_at_unchanged_density() {
    scenario(|| {
        let scene = Scene::new();
        scene.provider(&scene.styles(), "label { color: #ff0000; }");
        let second_server = FakeX::plain();
        let display = scene
            .runtime
            .context()
            .wait_future(
                scene
                    .runtime
                    .display_manager()
                    .open_display(&second_server.name(), None, DEADLINE),
                DEADLINE,
            )
            .unwrap()
            .unwrap();
        let screen = display.get_default_screen();
        let provider = CssProvider::new();
        provider
            .load_from_data("label { color: #0000ff; }", PRIORITY)
            .unwrap();
        scene
            .styles()
            .add_css_provider_for_screen(&screen.identity(), &provider, PRIORITY);
        let window = scene.window();
        let label = Label::new("Another screen");
        window
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        let context = label.widget().get_style_context().unwrap();
        assert_eq!(color(&context), RED);
        scene
            .runtime
            .context()
            .wait_future(window.set_screen(&screen), DEADLINE)
            .unwrap()
            .unwrap();
        assert_eq!(color(&context), BLUE);
        assert_eq!(context.get_screen(), Some(screen.identity()));
        window.widget().destroy();
    });
}

#[test]
fn theme_css_icons_refresh_and_keep_logical_geometry_at_fractional_density() {
    scenario(|| {
        let scene = Scene::new();
        let theme = scene.runtime.window_environment().icon_theme();
        for (name, color) in [("First", RED), ("Second", BLUE)] {
            for integer in [1, 2] {
                theme
                    .register_asset(IconAsset {
                        theme: name.into(),
                        name: "desktop-style".into(),
                        directory: IconDirectory::fixed(SIDE, integer).unwrap(),
                        source: IconAssetSource::Pixels(solid(
                            SIDE * integer,
                            if color == RED && integer == 2 {
                                DENSE_RED
                            } else {
                                color
                            },
                        )),
                    })
                    .unwrap();
            }
        }
        theme.set_custom_theme(Some("First")).unwrap();
        scene.provider(
            &scene.styles(),
            "label { background-image: -gtk-icontheme(\"desktop-style\"); }",
        );
        let window = scene.window();
        let label = Label::new("Theme icon");
        window
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        label.widget().show().unwrap();
        window.widget().show().unwrap();
        let context = label.widget().get_style_context().unwrap();
        let native = window.widget().get_window().unwrap();
        for (n, d) in [(1, 1), (5, 4), (3, 2), (2, 1), (1, 1)] {
            native
                .set_scale_factor(ScaleFactor::new(n, d).unwrap())
                .unwrap();
            let icon = image(&context);
            assert_eq!(first_pixel(&icon), if n > d { DENSE_RED } else { RED });
            let ink = icon
                .draw(LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: f64::from(SIDE),
                    height: f64::from(SIDE),
                })
                .unwrap()
                .unwrap();
            assert_eq!(ink.area.width, f64::from(SIDE));
            assert_eq!(ink.area.height, f64::from(SIDE));
        }
        let before = image(&context);
        let changes = Rc::new(Cell::new(0));
        let observed = changes.clone();
        context.connect_changed(move |_| observed.set(observed.get() + 1));
        theme.set_custom_theme(Some("Second")).unwrap();
        assert!(
            changes.get() > 0,
            "loaded theme edits invalidate CSS contexts"
        );
        let after = image(&context);
        assert_ne!(
            before, after,
            "theme edits must count as a redraw even with unchanged CSS"
        );
        assert_eq!(first_pixel(&after), BLUE);
        assert!(label.widget().take_style_error().is_none());
        window.widget().destroy();
    });
}

struct DensityResources;

impl ImageResourceProvider for DensityResources {
    fn open(&self, path: &str) -> io::Result<Box<dyn io::Read>> {
        let (side, color) = match path {
            "/hidpi-style/normal.png" => (SIDE, RED),
            "/hidpi-style/dense.png" => (SIDE * 2, BLUE),
            _ => return Err(io::ErrorKind::NotFound.into()),
        };
        let pixels = solid(side, color);
        let bytes = hex_toolkit::png::encode_png_rgba(
            pixels.dimensions(),
            pixels.surface().pixels(),
            RgbProfile::Srgb,
            hex_toolkit::png::PngEncodeOptions::default(),
        )
        .unwrap();
        Ok(Box::new(io::Cursor::new(bytes.into_bytes())))
    }
}

#[test]
fn shared_fonts_and_resource_density_preserve_logical_sizes_during_live_scaling() {
    scenario(|| {
        let scene = Scene::new();
        scene
            .runtime
            .resource_registry()
            .register_provider(Rc::new(DensityResources));
        scene.provider(&scene.styles(), "label { background-image: -gtk-scaled(url('resource:///hidpi-style/normal.png'), url('resource:///hidpi-style/dense.png')); }");
        let window = scene.window();
        let label = Label::new("Shared font and resource");
        window
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        label.widget().show().unwrap();
        window.widget().show().unwrap();
        let settings = scene
            .runtime
            .display_manager()
            .get_default_display()
            .unwrap()
            .get_settings()
            .unwrap();
        settings
            .set_property("gtk-font-name", SettingValue::Text(Some("Sans 10".into())))
            .unwrap();
        let context = label.widget().get_style_context().unwrap();
        let before = label.widget().get_preferred_size().unwrap().1;
        let native = window.widget().get_window().unwrap();
        for (n, d, color) in [
            (1, 1, RED),
            (5, 4, BLUE),
            (3, 2, BLUE),
            (2, 1, BLUE),
            (1, 1, RED),
        ] {
            native
                .set_scale_factor(ScaleFactor::new(n, d).unwrap())
                .unwrap();
            let asset = image(&context);
            assert_eq!(first_pixel(&asset), color);
            assert_eq!(asset.intrinsic_size().width, f64::from(SIDE));
            assert_eq!(asset.intrinsic_size().height, f64::from(SIDE));
            let measured = label.widget().get_preferred_size().unwrap().1;
            assert_eq!(measured.width, before.width);
            assert_eq!(measured.height, before.height);
        }
        settings
            .set_property("gtk-font-name", SettingValue::Text(Some("Sans 20".into())))
            .unwrap();
        let after = label.widget().get_preferred_size().unwrap().1;
        assert!(
            after.width > before.width,
            "live font settings must reshape the label"
        );
        assert!(after.height > before.height);
        assert!(label.widget().take_style_error().is_none());
        window.widget().destroy();
    });
}

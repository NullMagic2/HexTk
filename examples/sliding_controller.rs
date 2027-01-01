//! Render native stacked SlidingController examples. Pass a scale (1 or 2) and output directory.
#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::image::{Image, load_image_file_pixels};
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem, SlidingController};
use hex_toolkit::png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};

use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::widget_box::WidgetBox;

use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

fn bind_subtree(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            bind_subtree(&child, screen, env);
        }
    }
}

fn map_subtree(obj: &OwnedWidget) {
    let _ = obj.widget_state().set_mapped(true);
    if let Ok(children) = obj.all_children() {
        for child in children {
            map_subtree(&child);
        }
    }
}

fn save_png(surface: &CpuSurface, path: &Path) {
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(path, png.bytes()).expect("write png");
}

const W: i32 = 764;
const H: i32 = 584;

fn dropdown(env: &MenuEnvironment, names: &[&str]) -> Result<Menu, Box<dyn std::error::Error>> {
    let menu = Menu::new(env)?;
    menu.set_reserve_toggle_size(false)?;
    for name in names {
        menu.shell().append(&MenuItem::new_with_label(name)?)?;
    }
    menu.widget().show_all()?;
    Ok(menu)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args()
        .nth(2)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hextk-sliding-gallery"));
    std::fs::create_dir_all(&dir)?;
    let n = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1".into())
        .parse::<u32>()?;
    let scale = ScaleFactor::new(n, 1)?;
    let photo = load_image_file_pixels(
        Path::new("apps/hexface/assets/verano/ocaso.png"),
        PngDecodeOptions::pixbuf(),
    )?;
    for variant in [ThemeVariant::Light, ThemeVariant::Dark] {
        let look = if variant.is_dark() { "Dark" } else { "Light" };
        let theme = Theme::for_variant(variant);
        set_theme(theme.clone());
        set_effect_settings(EffectSettings::full());

        let win = Window::new();
        win.set_title(Some("Ocaso.png"))?;
        let hb = win.install_base_header_bar(Some("Ocaso.png"), true)?;
        hb.synchronize_window_controls(
            HeaderBarDecorationContext {
                is_toplevel: true,
                sovereign: true,
                resizable: true,
                deletable: true,
                maximized: false,
                window_icon_available: false,
                application_menu_available: false,
                shell_shows_application_menu: false,
            },
            None,
        )?;
        win.set_default_size(W, H);
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        let me = MenuEnvironment::default();

        let selector = SlidingController::new(&me);
        selector.append("Library")?;
        let edit = selector.append("Edit")?;
        selector.append("Compare")?;
        selector.append("Slideshow")?;

        let commands = SlidingController::menu_bar(&me);
        for label in ["Undo", "Redo", "Crop"] {
            commands.append(label)?;
        }
        let adjust = dropdown(&me, &["Brightness…", "Contrast…", "Saturation…"])?;
        let formats = dropdown(&me, &["PNG image…", "JPEG image…", "WebP image…"])?;
        commands.append_menu("Adjust", &adjust)?;
        let export = commands.append_menu("Export", &formats)?;
        // Context changes only affect the associated command strip.
        let edit_commands = commands.clone();
        let edit_id = edit.id();
        selector.connect_changed(move |current| {
            let _ = edit_commands.shell().cancel();
            let _ = edit_commands
                .widget()
                .set_child_visible(current.id() == edit_id);
        });
        selector.select(&edit)?;
        for row in [&selector, &commands] {
            row.widget().set_margin_top(10);
            row.widget().set_margin_start(16);
            row.widget().set_margin_end(16);
            root.pack_start(OwnedWidget::new(row.clone()), false, true, 0)?;
        }
        let photo_view =
            Image::new_from_scaled_pixels(photo.clone(), PixelDimensions::new(720, 405)?)?;
        root.pack_start(OwnedWidget::new(photo_view), true, true, 0)?;
        win.set_child(Some(&OwnedWidget::new(root)))?;
        let display = GdkDisplay::new(":99")?;
        let screen = GdkScreen::new(&display, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        let _binding = engine.bind_screen(&env, &screen);
        bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
        win.widget().show_all()?;

        // Draw the actual popup separately, as its window is outside the offscreen toplevel.
        bind_subtree(&OwnedWidget::new(formats.clone()), &screen, &env);
        formats.widget().set_mapped(true)?;
        commands.shell().select_item(&export)?;
        formats.shell().select_first(true)?;
        formats.shell().move_selected(1)?;
        let mut surface = win.render_offscreen_surface(W as u32, H as u32, scale)?;
        let r = export.widget().allocation();
        let (_, size) = formats.widget().get_preferred_size()?;
        let (w, h) = (r.width.max(size.width), size.height);
        formats.allocate(
            GdkRectangle {
                x: 0,
                y: 0,
                width: w,
                height: h,
            },
            -1,
        )?;
        formats.toplevel().unwrap().widget().show_all()?;
        map_subtree(&OwnedWidget::new(formats.clone()));
        let dims = PixelDimensions::new(w as u32 * n, h as u32 * n)?;
        let popup = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?));
        let ctx = WidgetDrawContext::new(popup.clone(), PixelRect::new(0, 0, w as u32, h as u32)?)
            .with_scale(scale)?
            .with_direct_surface(true);
        formats.widget().draw_checked(&ctx)?;
        let b = commands.widget().allocation();
        surface.blit(
            &popup.borrow(),
            dims.bounds(),
            i64::from(r.x + r.width - w) * i64::from(n),
            i64::from(b.y + b.height) * i64::from(n),
        )?;
        let out = dir.join(format!("SlidingController-{look}-{n}x.png"));
        save_png(&surface, &out);
        println!(
            "{} {:?} {:?}",
            out.display(),
            selector.widget().allocation(),
            b
        );
    }
    Ok(())
}

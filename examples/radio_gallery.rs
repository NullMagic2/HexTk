//! Render native radio menu and toolbar choices. Pass a scale (1 or 2) and output directory.
#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::image::Image;
use hex_toolkit::menu::{
    ImageMenuItem, Menu, MenuBar, MenuEnvironment, MenuItem, SeparatorMenuItem,
};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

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

fn symbolic_svg(path_body: &str, stroke: hex_toolkit::theme::ThemeColor) -> Image {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" width="18" height="18" fill="none" stroke="{stroke}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{path_body}</svg>"#
    );
    let doc = SvgDocument::parse(svg.as_bytes()).expect("parse symbolic svg");
    let pixels = doc.render(36, 36, None).expect("render svg");
    Image::new_from_scaled_pixels(Arc::new(pixels), PixelDimensions::new(18, 18).unwrap())
        .expect("scaled image")
}
fn map_subtree(obj: &OwnedWidget) {
    let _ = obj.widget_state().set_mapped(true);
    if let Ok(children) = obj.all_children() {
        for child in children {
            map_subtree(&child);
        }
    }
}

fn draw_popup_with_shadow(
    surface: &Rc<RefCell<CpuSurface>>,
    menu: &Menu,
    x: i32,
    y: i32,
    scale: ScaleFactor,
    dark: bool,
) -> GdkRectangle {
    let (_, nat) = menu
        .widget()
        .get_preferred_size()
        .expect("menu preferred size");
    let w = nat.width.max(192);
    let h = nat.height.max(40);
    menu.allocate(
        GdkRectangle {
            x: 0,
            y: 0,
            width: w,
            height: h,
        },
        -1,
    )
    .expect("alloc menu");
    if let Some(t) = menu.toplevel() {
        let _ = t.widget().show_all();
        let _ = t.widget().set_mapped(true);
    }
    map_subtree(&OwnedWidget::new(menu.clone()));

    // Subtle soft drop shadow beneath popup frame (outside visible frame, respecting corners).
    let full_logical = PixelRect::new(0, 0, W as u32, H as u32).unwrap();
    let base_ctx = WidgetDrawContext::new(surface.clone(), full_logical)
        .with_scale(scale)
        .expect("scale");
    let shadow_alpha = if dark { 52 } else { 22 };
    for (expand, dy, a) in [
        (3_i64, 3_i64, shadow_alpha / 2),
        (1_i64, 2_i64, shadow_alpha),
    ] {
        if let Ok(sr) = PixelRect::new(
            i64::from(x) - expand,
            i64::from(y) + dy - expand / 2,
            (w as i64 + expand * 2).max(1) as u32,
            (h as i64 + expand * 2).max(1) as u32,
        ) {
            let _ = base_ctx.fill_rounded_box(
                sr,
                9.0,
                RgbaPixel::new(10, 18, 32, a),
                0,
                RgbaPixel::TRANSPARENT,
            );
        }
    }

    let phys_w = scale.snap_edge(i64::from(w)).unwrap_or(i64::from(w)).max(1) as u32;
    let phys_h = scale.snap_edge(i64::from(h)).unwrap_or(i64::from(h)).max(1) as u32;
    let phys_x = scale.snap_edge(i64::from(x)).unwrap_or(i64::from(x));
    let phys_y = scale.snap_edge(i64::from(y)).unwrap_or(i64::from(y));
    let popup_dims = hex_toolkit::geometry::PixelDimensions::new(phys_w, phys_h).unwrap();
    let popup_surf = Rc::new(RefCell::new(
        CpuSurface::new(popup_dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let menu_ctx = WidgetDrawContext::new(
        popup_surf.clone(),
        PixelRect::new(0, 0, w as u32, h as u32).unwrap(),
    )
    .with_scale(scale)
    .expect("menu scale")
    .with_direct_surface(true);
    menu.widget().draw_checked(&menu_ctx).expect("draw popup");
    let popup_borrowed = popup_surf.borrow();
    let _ = surface.borrow_mut().blit(
        &popup_borrowed,
        popup_borrowed.dimensions().bounds(),
        phys_x,
        phys_y,
    );
    GdkRectangle {
        x,
        y,
        width: w,
        height: h,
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

use hex_toolkit::image::load_image_file_pixels;
use hex_toolkit::menu::RadioMenuItem;
use hex_toolkit::png::PngDecodeOptions;
use hex_toolkit::tool_item::{RadioToolButton, ToolEnvironment, Toolbar, ToolbarStyle};
const W: i32 = 552;
const H: i32 = 408;
const MODES: [&str; 3] = ["Actual size", "Fit to window", "Fill window"];
const ICONS: [&str; 3] = [
    r#"<rect x="2" y="2" width="14" height="14" rx="2"/><path d="M7 7l2-2v8M7 13h4"/>"#,
    r#"<path d="M2 6V3h3M13 3h3v3M2 12v3h3M13 15h3v-3"/><rect x="5" y="6" width="8" height="6" rx=".6"/>"#,
    r#"<path d="M2 7V2h5M11 2h5v5M2 11v5h5M11 16h5v-5M2 2l5 5M16 2l-5 5M2 16l5-5M16 16l-5-5"/>"#,
];
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args()
        .nth(2)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hextk-radio-gallery"));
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
        for popup in [true, false] {
            let theme = Theme::for_variant(variant);
            set_theme(theme.clone());
            set_effect_settings(EffectSettings::full());
            let dark = variant.is_dark();
            let ink = theme.palette.text.primary;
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
            let bar = MenuBar::new(&me);
            let view = MenuItem::new_with_label("View")?;
            let menu = Menu::new(&me)?;
            if popup {
                for title in ["File", "Edit"] {
                    bar.shell().append(&MenuItem::new_with_label(title)?)?;
                }
                view.set_submenu(Some(&menu))?;
                bar.shell().append(&view)?;
                bar.shell().append(&MenuItem::new_with_label("Help")?)?;
                let mut choices = vec![];
                for text in MODES {
                    let choice = RadioMenuItem::new_with_label(choices.first(), text)?;
                    menu.shell().append(choice.item())?;
                    choices.push(choice);
                }
                choices[1].check().set_active(true)?;
                assert_eq!(
                    choices
                        .iter()
                        .map(|c| c.check().get_active())
                        .collect::<Vec<_>>(),
                    [false, true, false]
                );
                menu.shell()
                    .append(&SeparatorMenuItem::new()?.menu_item())?;
                for (text, sign) in [("Zoom in", "M7.5 5v5M5 7.5h5"), ("Zoom out", "M5 7.5h5")] {
                    let icon = symbolic_svg(
                        &format!(
                            r#"<circle cx="7.5" cy="7.5" r="5.6"/><path d="M12 12l4 4{sign}"/>"#
                        ),
                        ink,
                    );
                    let entry = ImageMenuItem::new_with_label(text)?;
                    entry.set_always_show_image(true)?;
                    entry.set_image(Some(&icon))?;
                    menu.shell().append(&entry.item())?;
                }
                root.pack_start(OwnedWidget::new(bar.clone()), false, false, 0)?;
            } else {
                let env = ToolEnvironment::new();
                let toolbar = Toolbar::new(&env);
                toolbar.set_style(ToolbarStyle::BothHorizontal)?;
                toolbar.set_show_arrow(false)?;
                toolbar
                    .widget()
                    .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
                toolbar.widget().set_margin_top(9);
                toolbar.widget().set_margin_bottom(4);
                let mut tools = vec![];
                for (text, path) in MODES.into_iter().zip(ICONS) {
                    let radio = RadioToolButton::new(&env, tools.first())?;
                    radio.item().set_is_important(true)?;
                    radio.tool_button().set_label(Some(text))?;
                    let icon = symbolic_svg(path, ink);
                    radio
                        .tool_button()
                        .set_icon_widget(Some(OwnedWidget::new(icon)))?;
                    toolbar.insert(radio.item(), -1)?;
                    tools.push(radio);
                }
                tools[1].toggle().set_active(true)?;
                assert_eq!(
                    tools
                        .iter()
                        .map(|c| c.toggle().get_active())
                        .collect::<Vec<_>>(),
                    [false, true, false]
                );
                root.pack_start(OwnedWidget::new(toolbar), false, false, 0)?;
            }
            let photo_view =
                Image::new_from_scaled_pixels(photo.clone(), PixelDimensions::new(512, 288)?)?;
            root.pack_start(OwnedWidget::new(photo_view), true, true, 0)?;
            win.set_child(Some(&OwnedWidget::new(root)))?;
            let display = GdkDisplay::new(":99")?;
            let screen = GdkScreen::new(&display, 0, ":99.0")?;
            let env = win.environment().style_environment();
            let engine = StyleEngine::new(theme);
            let _binding = engine.bind_screen(&env, &screen);
            bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
            win.widget().show_all()?;
            if popup {
                bind_subtree(&OwnedWidget::new(menu.clone()), &screen, &env);
                menu.widget().show_all()?;
                // Offscreen rendering has no native popup window. Draw the menu below.
                menu.widget().set_mapped(true)?;
                bar.shell().select_item(&view)?;
                assert_eq!(bar.shell().get_selected_item().unwrap().id(), view.id());
            }
            let surface = Rc::new(RefCell::new(
                win.render_offscreen_surface(W as u32, H as u32, scale)?,
            ));
            if popup {
                let b = bar.widget().allocation();
                draw_popup_with_shadow(
                    &surface,
                    &menu,
                    view.widget().allocation().x,
                    b.y + b.height - 1,
                    scale,
                    dark,
                );
            }
            let name = if popup {
                "RadioMenuItem"
            } else {
                "RadioToolButton"
            };
            let look = if dark { "Dark" } else { "Light" };
            let out = dir.join(format!("{name}-{look}-{n}x.png"));
            save_png(&surface.borrow(), &out);
            println!("{}", out.display());
        }
    }
    Ok(())
}

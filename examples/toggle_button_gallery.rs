//! Native HexTk demonstration for Classic ToggleButton matching the Gemini Neon reference
//! (regular 560 px and narrow 320 px layouts, Off/On pair, and Bold/Italic/Underline/Strikethrough
//! formatting toolbar with live sample text).
//!
//! Capture headless PNGs:
//!   cargo run --example toggle_button_gallery -- --capture-dir /tmp/hextk_toggle
//!   cargo run --example toggle_button_gallery -- --notes-only --capture-dir /tmp/hextk_notes
//!   cargo run --example toggle_button_gallery -- --statusbar-only --capture-dir /tmp/hextk_status

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::frame::{Frame, FrameRelief};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{Image, ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use hex_toolkit::label_decoration::{LabelAlignment, LabelDecoration, LabelRuleStyle, SectionHeading};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant};
use hex_toolkit::widget::{Label, ToggleButton, WidgetStateFlags};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TOGGLE_GALLERY_CSS: &str = "
label.toggle-state-caption {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 500;
    color: #475166;
    background-color: transparent;
}
button.demo-toggle label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 500;
}
frame.toggle-paper {
    background-color: #fafbfd;
}
label.toggle-sample {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 17px;
    color: #263144;
    background-color: transparent;
}
";

const TOGGLE_GALLERY_DARK_CSS: &str = "
label.toggle-state-caption {
    color: #aeb7c7;
}
frame.toggle-paper {
    background-color: #242830;
}
label.toggle-sample {
    color: #eceff4;
}
";

fn format_icon_svg(kind: &str, color_hex: &str) -> String {
    let body = match kind {
        "notes" => r#"<path d="M7 4.5V2.7Q7 1.5 8.2 1.5H14L18.5 6v7q0 1-1 1H15M14 1.5V6h4.5M1.5 6.5q0-1 1-1H9l4 4v8q0 1-1 1H2.5q-1 0-1-1zM9 5.5v4h4" stroke-width="1.3"/>"#,
        "saved" => r#"<circle cx="10" cy="10" r="8.4" stroke-width="1.5"/><path d="m6 10 2.6 2.6 5.4-5.4" stroke-width="1.6"/>"#,
        "bold" => r#"<path d="M5.5 3.5h5.2a3.3 3.3 0 0 1 0 6.6H5.5zM5.5 10.1h6.0a3.4 3.4 0 0 1 0 6.8H5.5z" stroke-width="2.1"/>"#,
        "italic" => r#"<path d="M8.5 4h5M6.5 16h5M11 4L9 16" stroke-width="1.9"/>"#,
        "underline" => r#"<path d="M6 4v5.8a4 4 0 0 0 8 0V4M5.5 16.5h9" stroke-width="1.9"/>"#,
        _ => r#"<path d="M13.5 6.3c0-1.6-1.6-2.6-3.7-2.6-2.1 0-3.5 1.0-3.5 2.5 0 1.4 1.1 2.1 3.6 2.7 2.5.6 3.9 1.4 3.9 3.0 0 1.8-1.6 3.0-4.0 3.0-2.2 0-3.8-1.0-4.0-2.6M4 10h12" stroke-width="1.9"/>"#,
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="20" height="20" fill="none" stroke="{color_hex}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}

struct FormatIconProvider {
    color_hex: String,
}

impl ImageIconProvider for FormatIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else {
            return Ok(None);
        };
        let logical = if request.width > 0 { request.width } else { 19 };
        let px = scale.snap_edge(i64::from(logical)).unwrap_or(i64::from(logical)).max(16) as u32;
        let svg = format_icon_svg(name, &self.color_hex);
        let doc = SvgDocument::parse(svg.as_bytes()).map_err(|_| {
            hex_toolkit::ToolkitError::new(
                hex_toolkit::ErrorDomain::Render,
                hex_toolkit::ErrorKind::InvalidArgument,
                "format icon svg",
            )
        })?;
        let pixels = doc.render(px, px, None).map_err(|_| {
            hex_toolkit::ToolkitError::new(
                hex_toolkit::ErrorDomain::Render,
                hex_toolkit::ErrorKind::Render,
                "format icon render",
            )
        })?;
        Ok(Some(Arc::new(pixels)))
    }
}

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

fn attach_gallery_theme(win: &Window, theme: Theme) -> StyleEngine {
    let is_dark = theme.variant == ThemeVariant::Dark;
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    let app = CssProvider::new();
    let mut css = String::from(TOGGLE_GALLERY_CSS);
    if is_dark {
        css.push_str(TOGGLE_GALLERY_DARK_CSS);
    }
    app.load_from_data(&css, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .expect("gallery css");
    let _app_binding =
        env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn make_format_icon(kind: &str, active: bool, is_dark: bool) -> Image {
    let color = match (kind, is_dark, active) {
        ("saved", false, _) => "#007e79",
        ("saved", true, _) => "#62d7c8",
        (_, false, false) => "#242b38",
        (_, false, true) => "#243a60",
        (_, true, false) => "#eceff4",
        (_, true, true) => "#f2f6ff",
    };
    let provider = Rc::new(FormatIconProvider {
        color_hex: color.to_owned(),
    });
    let img = Image::new_from_icon_name(Some(kind), IconSize::BUTTON, provider).expect("format icon");
    img.set_pixel_size(19).unwrap();
    img.widget().set_visible(true).unwrap();
    img
}

fn format_sample_markup(bold: bool, italic: bool, underline: bool, strike: bool) -> String {
    let mut s = String::from("HexTk Classic");
    if bold {
        s = format!("<b>{s}</b>");
    }
    if italic {
        s = format!("<i>{s}</i>");
    }
    if underline {
        s = format!("<u>{s}</u>");
    }
    if strike {
        s = format!("<s>{s}</s>");
    }
    s
}

pub struct ToggleButtonsGallery {
    pub window: Window,
    pub off_toggle: ToggleButton,
    pub on_toggle: ToggleButton,
    pub off_caption: Label,
    pub on_caption: Label,
    pub bold: ToggleButton,
    pub italic: ToggleButton,
    pub underline: ToggleButton,
    pub strike: ToggleButton,
    pub sample: Label,
    pub style_engine: StyleEngine,
}

fn gallery_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).unwrap();
    let bar = win.install_base_header_bar(Some(title), true).unwrap();
    bar.synchronize_window_controls(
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
    )
    .unwrap();

    win
}

pub fn build_toggle_buttons_gallery(theme: Theme, narrow: bool) -> ToggleButtonsGallery {
    let is_dark = theme.variant == ThemeVariant::Dark;
    let win = gallery_window("Toggle buttons");

    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 20 } else { 24 });
    let rw = root.widget();
    rw.set_margin_start(if narrow { 16 } else { 32 });
    rw.set_margin_end(if narrow { 16 } else { 32 });
    rw.set_margin_top(if narrow { 18 } else { 22 });
    rw.set_margin_bottom(if narrow { 20 } else { 26 });
    rw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    // Row 1: Off / On independent toggle button pair with live captions.
    let states_grid = Grid::new();
    states_grid.set_column_homogeneous(true);
    states_grid.set_column_spacing(if narrow { 12 } else { 24 });
    states_grid.set_row_spacing(10);
    states_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    states_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let off_caption = Label::new("Off");
    off_caption.set_alignment(LabelAlignment::Center);
    if let Ok(ctx) = off_caption.widget().get_style_context() {
        let _ = ctx.add_class("toggle-state-caption");
    }
    let on_caption = Label::new("On");
    on_caption.set_alignment(LabelAlignment::Center);
    if let Ok(ctx) = on_caption.widget().get_style_context() {
        let _ = ctx.add_class("toggle-state-caption");
    }

    let off_toggle = ToggleButton::new("Toggle button");
    off_toggle.widget().set_size_request(-1, 40);
    off_toggle.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    off_toggle.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    if let Ok(ctx) = off_toggle.widget().get_style_context() {
        let _ = ctx.add_class("demo-toggle");
    }

    let on_toggle = ToggleButton::new("Toggle button");
    on_toggle.set_active(true).unwrap();
    on_toggle.widget().set_size_request(-1, 40);
    on_toggle.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    on_toggle.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    if let Ok(ctx) = on_toggle.widget().get_style_context() {
        let _ = ctx.add_class("demo-toggle");
    }

    {
        let cap = off_caption.clone();
        let _ = off_toggle.connect_toggled(move |c| {
            let _ = cap.set_text(if c.current { "On" } else { "Off" });
        });
    }
    {
        let cap = on_caption.clone();
        let _ = on_toggle.connect_toggled(move |c| {
            let _ = cap.set_text(if c.current { "On" } else { "Off" });
        });
    }

    states_grid.attach_object(OwnedWidget::new(off_caption.clone()), GridAttachment::new(0, 0, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(on_caption.clone()), GridAttachment::new(1, 0, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(off_toggle.clone()), GridAttachment::new(0, 1, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(on_toggle.clone()), GridAttachment::new(1, 1, 1, 1).unwrap()).unwrap();
    root.pack_start(OwnedWidget::new(states_grid), false, true, 0).unwrap();

    // Row 2: Text formatting section heading + B/I/U/S toolbar + live sample frame.
    let fmt_sec = WidgetBox::new(BoxOrientation::Vertical, 14);
    fmt_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    let heading = SectionHeading::new("Text formatting");
    heading.set_decoration(LabelDecoration::Trailing);
    heading.set_rule_style(LabelRuleStyle::Single);
    heading.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    heading.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    fmt_sec.pack_start(heading.into_owned_widget(), false, true, 0).unwrap();

    let tools = WidgetBox::new(BoxOrientation::Horizontal, if narrow { 10 } else { 8 });
    tools.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);

    let make_tool = |kind: &'static str, name: &str, active: bool| -> ToggleButton {
        let btn = ToggleButton::new_empty();
        if active {
            btn.set_active(true).unwrap();
        }
        let img = make_format_icon(kind, active, is_dark);
        btn.button().set_image(Some(&img)).unwrap();
        btn.widget().set_size_request(if narrow { 45 } else { 42 }, 38);
        if let Ok(acc) = btn.widget().get_accessible() {
            acc.set_name(Some(name));
        }
        let b_clone = btn.clone();
        let _ = btn.connect_toggled(move |c| {
            let next = make_format_icon(kind, c.current, is_dark);
            let _ = b_clone.button().set_image(Some(&next));
        });
        btn
    };

    let bold = make_tool("bold", "Bold", true);
    let italic = make_tool("italic", "Italic", false);
    let underline = make_tool("underline", "Underline", false);
    let strike = make_tool("strike", "Strikethrough", false);

    for t in [&bold, &italic, &underline, &strike] {
        tools.pack_start(OwnedWidget::new(t.clone()), false, false, 0).unwrap();
    }
    fmt_sec.pack_start(OwnedWidget::new(tools), false, false, 0).unwrap();

    let paper = Frame::new(None).unwrap();
    paper.set_relief(FrameRelief::Outline).unwrap();
    paper.set_padding(12, 10).unwrap();
    paper.widget().set_size_request(-1, 48);
    paper.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    paper.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    if let Ok(ctx) = paper.widget().get_style_context() {
        let _ = ctx.add_class("toggle-paper");
    }
    let sample = Label::new("");
    sample.set_alignment(LabelAlignment::Center);
    sample.set_markup(format_sample_markup(true, false, false, false)).unwrap();
    if let Ok(ctx) = sample.widget().get_style_context() {
        let _ = ctx.add_class("toggle-sample");
    }
    paper.set_content(Some(OwnedWidget::new(sample.clone()))).unwrap();
    fmt_sec.pack_start(OwnedWidget::new(paper), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(fmt_sec), false, true, 0).unwrap();

    let update_sample = {
        let (b, i, u, s, lbl) = (bold.clone(), italic.clone(), underline.clone(), strike.clone(), sample.clone());
        Rc::new(move || {
            let _ = lbl.set_markup(format_sample_markup(
                b.is_active(),
                i.is_active(),
                u.is_active(),
                s.is_active(),
            ));
        })
    };
    for t in [&bold, &italic, &underline, &strike] {
        let cb = update_sample.clone();
        let _ = t.connect_toggled(move |_| cb());
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let style_engine = attach_gallery_theme(&win, theme);
    ToggleButtonsGallery {
        window: win,
        off_toggle,
        on_toggle,
        off_caption,
        on_caption,
        bold,
        italic,
        underline,
        strike,
        sample,
        style_engine,
    }
}

fn save_png(dir: &Path, name: &str, surface: &CpuSurface) {
    let path = dir.join(format!("{name}.png"));
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
}

/// The report's Notes scene uses stock controls without the formatting demo's CSS.
fn capture_notes(dir: &Path, theme: Theme, variant: &str, status_only: bool) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
    const GAP: i32 = 5;
    use hex_toolkit::{LinkButton, ListBox, MenuButton, SearchEntry, Statusbar, TextView, VSeparator};

    hex_toolkit::theme::set_theme(theme.clone());
    let win = gallery_window("Notes");
    let root = WidgetBox::new(BoxOrientation::Vertical, 18);
    root.widget().set_margin_start(20);
    root.widget().set_margin_end(20);
    root.widget().set_margin_top(18);
    root.widget().set_margin_bottom(18);

    let toolbar = WidgetBox::new(BoxOrientation::Horizontal, 10);
    let start = std::time::Instant::now();
    let search = SearchEntry::new(move || start.elapsed().as_nanos() as u64)?;
    search.entry().set_placeholder_text(Some("Search notes"))?;
    let pin = ToggleButton::new("Pinned");
    pin.widget().set_size_request(98, 40);
    let options = MenuButton::new();
    options.set_caption("Options")?;
    let menu = Menu::new(&MenuEnvironment::default())?;
    use hex_toolkit::accelerator::{AcceleratorLabel, AcceleratorPolicy};
    use hex_toolkit::menu::{MenuProperty, MenuPropertyValue, SeparatorMenuItem};
    menu.set_reserve_toggle_size(false)?;
    menu.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    menu.widget().set_size_request(204, -1);
    menu.set_property(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(GAP))?;
    let policy = AcceleratorPolicy::default();
    for (title, shortcut) in [("New note", "<Control>n"), ("Duplicate", "<Control>d")] {
        let item = MenuItem::new_with_label(title)?;
        let child = item.button().get_child().expect("menu caption");
        let caption = child.downcast_ref::<AcceleratorLabel>().expect("accelerator label");
        caption.set_accel(policy.parse(shortcut)?)?;
        menu.shell().append(&item)?;
    }
    menu.shell().append(&MenuItem::new_with_label("Export…")?)?;
    menu.shell().append(&SeparatorMenuItem::new()?.menu_item())?;
    menu.shell().append(&MenuItem::new_with_label("Preferences…")?)?;
    for item in menu.shell().items() { OwnedWidget::new(item).show_all()?; }
    options.set_popup(Some(&menu))?;
    options.widget().set_size_request(108, 40);
    toolbar.pack_start(OwnedWidget::new(search), true, true, 0)?;
    toolbar.pack_start(OwnedWidget::new(pin.clone()), false, true, 0)?;
    toolbar.pack_start(OwnedWidget::new(options.clone()), false, true, 0)?;
    root.pack_start(OwnedWidget::new(toolbar), false, true, 0)?;

    let body = WidgetBox::new(BoxOrientation::Horizontal, 12);
    let list = ListBox::new();
    list.widget().set_size_request(150, -1);
    for title in ["Project notes", "Ideas", "Reading list", "Archive"] {
        let name = Label::new(title);
        name.set_xalign(0.0);
        list.insert(OwnedWidget::new(name), -1)?;
    }
    let project = list.row_at_index(0).expect("Project notes");
    let ideas = list.row_at_index(1).expect("Ideas");
    list.select_row(Some(&project))?;
    let editor = TextView::new()?;
    editor.set_left_margin(12);
    editor.set_top_margin(10);
    editor.set_cursor_visible(false)?;
    editor.get_buffer().set_text("Project notes\n\nReview the calendar layout.\nCompare the two color palettes.")?;
    body.pack_start(OwnedWidget::new(list), false, true, 0)?;
    body.pack_start(OwnedWidget::new(VSeparator::new()), false, true, 0)?;
    body.pack_start(OwnedWidget::new(editor), true, true, 0)?;
    root.pack_start(OwnedWidget::new(body), true, true, 0)?;

    let status = Statusbar::new()?;
    status.push(status.get_context_id("Notes")?, "4 notes")?;
    let area = status.get_message_area();
    let dark = theme.variant == ThemeVariant::Dark;
    let icon = area.pack_start(OwnedWidget::new(make_format_icon("notes", false, dark)), false, false, 0)?;
    area.reorder_child(icon, 0)?;
    let link = LinkButton::new_with_label("https://example.org", Some("Project website"))?;
    if status_only {
        area.pack_end(OwnedWidget::new(Label::new("Saved")), false, false, 0)?;
        area.pack_end(OwnedWidget::new(make_format_icon("saved", false, dark)), false, false, 0)?;
    } else {
        area.pack_end(OwnedWidget::new(link.clone()), false, true, 0)?;
    }
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.pack_start(OwnedWidget::new(root), true, true, 0)?;
    column.pack_end(OwnedWidget::new(status.clone()), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(column)))?;

    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    bind_subtree(&OwnedWidget::new(menu.clone()), &screen, &env);
    if status_only {
        use hex_toolkit::StatusbarStyle;
        pin.set_active(true)?;
        for style in [StatusbarStyle::Sunken, StatusbarStyle::Bevel, StatusbarStyle::Embossed, StatusbarStyle::Dashed] {
            status.set_style(style)?;
            for scale in [1, 2] {
                let surface = win.render_offscreen_surface(528, 381, ScaleFactor::new(scale, 1)?)?;
                save_png(dir, &format!("status_{variant}_{style:?}_{scale}x").to_lowercase(), &surface);
            }
        }
        return Ok(());
    }
    use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
    for state in [
        "on", "link_hover", "link_pressed", "link_focus", "link_visited", "link_disabled",
        "open", "off", "hover", "list_hover", "list_disabled", "disabled",
    ] {
        link.widget().set_sensitive(state != "link_disabled")?;
        link.set_visited(state == "link_visited")?;
        if state == "link_focus" || link.widget().has_focus() {
            let focused = state == "link_focus";
            if focused { link.widget().grab_focus()?; } else { win.set_focus(None)?; }
            let mut event = GdkEvent::new(GdkEventType::FocusChange);
            event.set_payload(GdkEventPayload::Focus { in_: focused })?;
            link.widget().send_focus_change(&event, true);
        }
        if state == "link_pressed" {
            link.widget().set_state_flags(WidgetStateFlags::ACTIVE, false)?;
        } else {
            link.widget().unset_state_flags(WidgetStateFlags::ACTIVE)?;
        }
        for (widget, hover) in [
            (options.widget(), "hover"), (ideas.widget(), "list_hover"),
            (link.widget().clone(), "link_hover"),
        ] {
            if state == hover {
                widget.set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
            } else {
                widget.unset_state_flags(WidgetStateFlags::PRELIGHT)?;
            }
        }
        ideas.widget().set_sensitive(state != "list_disabled")?;
        if state == "disabled" { options.set_popup(None)?; }
        options.body().set_active(state == "open")?;
        if let Some(error) = options.take_error() { return Err(error.into()); }
        if state == "open" {
            assert!(menu.widget().is_visible());
            menu.shell().select_item(&menu.shell().items()[1])?;
        }
        pin.set_active(state != "off")?;
        for scale in [1, 2] {
            let surface = win.render_offscreen_surface(528, 381, ScaleFactor::new(scale, 1)?)?;
            // The popup has its own native window. In headless captures draw it
            // on the same surface as the owner using the Menu widget's own painter.
            let surface = if state == "open" {
                use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
                use hex_toolkit::widget::WidgetDrawContext;
                let anchor = options.widget().allocation();
                let popup = menu.widget();
                let width = popup.get_preferred_width()?.natural;
                let height = popup.get_preferred_height_for_width(width)?.natural;
                let rect = GdkRectangle {
                    x: anchor.x + anchor.width - width, y: anchor.y + anchor.height + GAP,
                    width, height,
                };
                fn map_popup(obj: &OwnedWidget) -> Result<(), hex_toolkit::ToolkitError> {
                    let widget = obj.widget_state();
                    widget.set_mapped(widget.is_visible() && widget.is_child_visible())?;
                    for child in obj.all_children()? { map_popup(&child)?; }
                    Ok(())
                }
                menu.toplevel().expect("menu window").widget().show()?;
                popup.size_allocate(rect)?;
                for item in menu.shell().items() { map_popup(&OwnedWidget::new(item))?; }
                let target = Rc::new(std::cell::RefCell::new(surface));
                let ctx = WidgetDrawContext::new(target.clone(), PixelDimensions::new(528,381)?.bounds())
                    .with_scale(ScaleFactor::new(scale, 1)?)?.with_direct_surface(true);
                popup.draw_checked(&ctx)?;
                drop(ctx);
                Rc::try_unwrap(target).ok().expect("popup surface").into_inner()
            } else { surface };
            save_png(dir, &format!("notes_{variant}_{state}_{scale}x"), &surface);
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args
        .windows(2)
        .find(|w| w[0] == "--capture-dir")
        .map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("target/toggle_gallery"));
    std::fs::create_dir_all(&dir).expect("create dir");

    let status_only = args.iter().any(|s| s == "--statusbar-only");
    if status_only || args.iter().any(|s| s == "--notes-only") {
        capture_notes(&dir, Theme::light(), "light", status_only).expect("light Notes capture");
        capture_notes(&dir, Theme::dark(), "dark", status_only).expect("dark Notes capture");
        return;
    }
    let g = build_toggle_buttons_gallery(Theme::light(), false);
    let s = g
        .window
        .render_offscreen_surface(560, 340, ScaleFactor::new(2, 1).unwrap())
        .expect("render toggle gallery");
    save_png(&dir, "hextk_toggle_buttons_200", &s);

    let gn = build_toggle_buttons_gallery(Theme::light(), true);
    let sn = gn
        .window
        .render_offscreen_surface(320, 340, ScaleFactor::new(2, 1).unwrap())
        .expect("render narrow toggle gallery");
    save_png(&dir, "hextk_toggle_buttons_narrow_200", &sn);
    capture_notes(&dir, Theme::light(), "light", status_only).expect("light Notes capture");
    capture_notes(&dir, Theme::dark(), "dark", status_only).expect("dark Notes capture");
    println!("Saved toggle button gallery captures in {}", dir.display());
}

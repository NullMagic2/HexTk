//! Native Field notes captures. The sample owns its content and supplies the application menu.
use super::*;
use BoxOrientation::{Horizontal, Vertical};
use hex_toolkit::{
    Application, ApplicationMenu, ApplicationMenuEntry, ApplicationRuntime, ApplicationWindow, ListBox, Separator,
    Statusbar, application::ApplicationMenuItem, css::CssProvider, image::load_image_file_pixels,
    png::PngDecodeOptions,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn menu_model(dark: bool) -> Result<ApplicationMenu> {
    let item = |label: &str, submenu| ApplicationMenuItem { label: label.into(), submenu };
    let commands = |names: &[&str]| ApplicationMenu::new(None, names.iter().map(|n| item(n, None)).collect());
    let section = |rows| -> Result<_> {
        Ok(ApplicationMenuEntry::Section { label: None, model: ApplicationMenu::from_entries(None, rows)? })
    };
    let command = |name, image: Image, key: &str, submenu| -> Result<_> {
        let pixels = image.pixels().unwrap();
        let png = encode_png_rgba(
            pixels.dimensions(),
            pixels.surface().pixels(),
            pixels.profile(),
            PngEncodeOptions::default(),
        )?;
        let icon =
            hex_toolkit::image::ImageGicon::Bytes { mime_type: "image/png".into(), bytes: Arc::from(png.bytes()) };
        let row = ApplicationMenuEntry::Item(item(name, submenu)).with_icon(Arc::new(icon));
        Ok(if key.is_empty() { row } else { row.with_accelerator(format!("<Control>{key}")) })
    };
    let file = ApplicationMenu::from_entries(
        None,
        vec![
            section(vec![
                command("New", icon_doc(dark), "n", None)?,
                command("Open…", icon_folder(dark), "o", None)?,
                command("Recent files", icon_clock(dark), "", Some(commands(&["Lake trail"])?))?,
            ])?,
            section(vec![
                command("Save", icon_save(dark), "s", None)?,
                command("Save As…", icon_save_as(dark), "<Shift>s", None)?,
            ])?,
            section(vec![
                command("Print…", icon_print(dark), "p", None)?,
                command("Close", icon_close(dark), "w", None)?,
            ])?,
        ],
    )?;
    Ok(ApplicationMenu::new(
        None,
        vec![
            item("File", Some(file)),
            item("Edit", Some(commands(&["Undo", "Redo"])?)),
            item("View", Some(commands(&["Sidebar"])?)),
            item("Help", Some(commands(&["About Field notes"])?)),
        ],
    )?)
}

fn document(theme: &Theme, lake: Image) -> Result<OwnedWidget> {
    let dark = theme.variant.is_dark();
    let notes = ListBox::new();
    notes.widget().set_size_request(176, -1);
    let css = CssProvider::new();
    css.load_from_data(
        "list, listbox { border: none; border-radius: 0px; padding: 14px 4px; background-color: transparent; }",
        1000,
    )?;
    notes.widget().get_style_context()?.add_provider(css.stylesheet());
    for name in ["Field notes", "Trail map", "Packing list", "Ideas"] {
        let row = WidgetBox::new(Horizontal, 10);
        row.widget().set_size_request(-1, 34);
        row.pack_start(OwnedWidget::new(icon_doc(dark)), false, false, 0)?;
        row.pack_start(OwnedWidget::new(Label::new(name)), false, false, 0)?;
        notes.insert(OwnedWidget::new(row), -1)?;
    }
    notes.select_row(notes.row_at_index(0).as_ref())?;

    let page = WidgetBox::new(Vertical, 14);
    let paper = theme.palette.surfaces.card.0;
    page.widget().connect_draw(move |e| {
        e.context.fill(e.context.clip, paper).expect("paper");
        false
    })?;
    let heading = Label::new("");
    heading.set_markup("<span size='x-large' weight='bold'>Lake trail</span>")?;
    heading.widget().set_margin_top(18);
    let text = Label::new("The morning mist lifted over the lake.\nWe followed the path through the pines.");
    for label in [heading, text] {
        label.set_xalign(0.);
        label.widget().set_margin_start(20);
        page.pack_start(OwnedWidget::new(label), false, true, 0)?;
    }
    page.pack_start(OwnedWidget::new(lake), true, true, 0)?;
    let split = WidgetBox::new(Horizontal, 0);
    split.pack_start(OwnedWidget::new(notes), false, true, 0)?;
    split.pack_start(OwnedWidget::new(Separator::new(Vertical)), false, true, 0)?;
    split.pack_start(OwnedWidget::new(page), true, true, 0)?;

    let status = Statusbar::new()?;
    status.push(status.get_context_id("notes")?, "4 notes")?;
    let area = status.get_message_area();
    let stack = symbolic_svg(r#"<path d="M1 5L9 1L17 5L9 9Z M1 9L9 13L17 9 M1 13L9 17L17 13"/>"#, dark);
    let icon = area.pack_start(OwnedWidget::new(stack), false, false, 0)?;
    area.reorder_child(icon, 0)?;
    area.pack_end(OwnedWidget::new(Label::new("Saved")), false, false, 0)?;
    let check = symbolic_svg(r##"<path d="M3 9L7 13L15 5" stroke="#329755" stroke-width="2.2"/>"##, dark);
    area.pack_end(OwnedWidget::new(check), false, false, 0)?;
    let body = WidgetBox::new(Vertical, 0);
    body.pack_start(OwnedWidget::new(split), true, true, 0)?;
    body.pack_end(OwnedWidget::new(status), false, true, 0)?;
    Ok(OwnedWidget::new(body))
}

pub(super) fn capture(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/assets/lake-trail.png");
    let pixels = load_image_file_pixels(&image, PngDecodeOptions::pixbuf())?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let app = Application::new(None, &ApplicationRuntime::default())?;
        app.register()?;
        app.set_menubar(Some(menu_model(theme.variant.is_dark())?))?;
        let view = ApplicationWindow::new(&app)?;
        let win = view.window();
        win.set_title(Some("Field notes"))?;
        let dark = theme.variant.is_dark();
        field_notes::add_actions(&view.header_bar().unwrap(), dark)?;
        let lake = Image::new_from_scaled_pixels(pixels.clone(), PixelDimensions::new(352, 198)?)?;
        view.set_child(Some(&document(&theme, lake)?))?;
        let bar = view.menubar().unwrap();
        let file = bar.shell().items()[0].clone();
        let popup = file.get_submenu().unwrap();
        let engine = StyleEngine::new(theme);
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
        bind_subtree(&OwnedWidget::new(popup.clone()), &screen, &env);
        popup.widget().show_all()?;
        for state in ["closed", "open"] {
            if state == "open" {
                // Offscreen captures have no native popup parent. Stage the active heading and draw the menu below.
                file.widget().set_state_flags(hex_toolkit::widget::WidgetStateFlags::SELECTED, false)?;
                let save_as = popup
                    .shell()
                    .items()
                    .into_iter()
                    .find(|i| i.get_label().unwrap().as_deref() == Some("Save As…"))
                    .unwrap();
                save_as.select()?;
            }
            for n in [1, 2] {
                let scale = ScaleFactor::new(n, 1)?;
                let frame = Rc::new(RefCell::new(win.render_offscreen_surface(570, 458, scale)?));
                if state == "open" {
                    let a = bar.widget().allocation();
                    draw_popup_with_shadow(
                        &frame,
                        &popup,
                        file.widget().allocation().x,
                        a.y + a.height - 1,
                        scale,
                        dark,
                    );
                }
                save_png(&frame.borrow(), &dir.join(format!("application_{state}_{name}_{n}x.png")));
            }
        }
        win.widget().destroy();
    }
    Ok(())
}

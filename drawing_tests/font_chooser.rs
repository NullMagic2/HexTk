use hex_toolkit::dialog::ResponseId;
use hex_toolkit::font_chooser::{
    FontChooserLevel, FontChooserProperty as P, FontChooserValue as V,
};
use hex_toolkit::system_fonts::default_font_map;
use hex_toolkit::text_attributes::{TEXT_FONT_SCALE, TextFontDescription};
use hex_toolkit::{
    FontButton, FontChooser, FontChooserDialog, FontChooserWidget, FontFace, FontMap, TreePath,
    TreeView,
};
use std::rc::Rc;

fn map() -> FontMap {
    let font = default_font_map().faces()[0].font();
    FontMap::new(
        [
            ("Beta", "Bold", 700),
            ("Alpha", "Regular", 400),
            ("Beta", "Regular", 400),
            ("Alpha", "Bold", 700),
        ]
        .into_iter()
        .map(|(family, style, weight)| {
            FontFace::new(
                font.clone(),
                TextFontDescription {
                    family: Some(family.into()),
                    weight,
                    ..Default::default()
                },
                style,
            )
            .unwrap()
        })
        .collect(),
    )
}
fn pick(tree: &TreeView, i: i32) {
    tree.set_cursor(&TreePath::from_indices(&[i]).unwrap(), None, false)
        .unwrap();
}
#[test]
fn families_are_unique_and_preserve_weight_size_and_edited_preview() {
    let c = FontChooserWidget::new(map()).unwrap();
    c.set_font("Alpha 12").unwrap();
    assert_eq!(c.family_list().visible_rows().unwrap().len(), 2);
    assert_eq!(c.style_list().visible_rows().unwrap().len(), 2);
    c.preview_entry().set_text("Δοκιμή · ação").unwrap();
    pick(&c.style_list(), 1);
    assert_eq!(c.font_desc().weight, 700);
    pick(&c.family_list(), 1);
    assert_eq!(c.font_family().unwrap().name(), "Beta");
    assert_eq!(c.font_desc().weight, 700);
    assert_eq!(c.font_size(), 12 * TEXT_FONT_SCALE);
    pick(&c.size_list(), 7);
    assert_eq!(c.font_size(), 16 * TEXT_FONT_SCALE);
    c.size_input().set_value(17.).unwrap();
    assert_eq!(c.font_size(), 17 * TEXT_FONT_SCALE);
    assert!(
        c.size_list()
            .get_selection()
            .get_selected_rows()
            .unwrap()
            .1
            .is_empty()
    );
    assert!(matches!(c.property(P::PreviewText),V::Text(t) if t=="Δοκιμή · ação"));
}
#[test]
fn filtering_changes_the_available_faces_and_clears_invalid_selection() {
    let c = FontChooserDialog::new(None, None, map()).unwrap();
    c.set_font("Beta 16").unwrap();
    let ok = c
        .dialog()
        .get_widget_for_response(ResponseId::OK)
        .unwrap()
        .widget_state();
    assert!(ok.is_effectively_sensitive());
    c.set_filter_func(Some(Rc::new(|family, face| {
        family.name() == "Alpha" || face.name() == "Regular"
    })))
    .unwrap();
    assert_eq!(c.style_list().visible_rows().unwrap().len(), 1);
    let search = c.search_entry();
    search.entry().set_text("no matches").unwrap();
    search.advance(u64::MAX).unwrap();
    assert!(c.family_list().visible_rows().unwrap().is_empty());
    assert!(c.get_font().is_none());
    assert!(!ok.is_effectively_sensitive());
    search.entry().set_text("").unwrap();
    assert!(ok.is_effectively_sensitive());
    assert_eq!(c.font_family().unwrap().name(), "Beta");
    c.set_font_map(Some(FontMap::new(Vec::new()))).unwrap();
    assert!(!ok.is_effectively_sensitive());
    c.set_font_map(None).unwrap();
    assert!(ok.is_effectively_sensitive());
}
#[test]
fn levels_and_preview_visibility_survive_show_all() {
    let c = FontChooser::new(map()).unwrap();
    c.set_property(P::Level, V::Level(FontChooserLevel::SIZE))
        .unwrap();
    c.set_property(P::ShowPreviewEntry, V::Boolean(false))
        .unwrap();
    c.widget().show_all().unwrap();
    assert!(!c.preview_entry().widget().is_visible());
    assert!(!c.style_list().widget().is_effectively_visible());
    assert!(c.size_list().widget().is_effectively_visible());
    c.set_property(P::Level, V::Level(FontChooserLevel::STYLE))
        .unwrap();
    assert!(c.style_list().widget().is_effectively_visible());
    assert!(!c.size_list().widget().is_effectively_visible());
}
#[test]
fn font_button_changes_only_on_acceptance() {
    let b = FontButton::new(map()).unwrap();
    b.set_font_name("Alpha 12").unwrap();
    let d = b.open_dialog().unwrap();
    d.set_font("Beta Bold 18").unwrap();
    d.dialog().response(ResponseId::CANCEL).unwrap();
    assert_eq!(b.font_name(), "Alpha 12");
    let d = b.open_dialog().unwrap();
    assert_eq!(d.font(), "Alpha 12");
    d.set_font("Beta Bold 18").unwrap();
    d.dialog().response(ResponseId::OK).unwrap();
    assert_eq!(b.font_name(), "Beta Bold 18");
}

#[test]
fn chooser_fits_below_titlebar_and_above_actions_at_both_scales() {
    use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
    use hex_toolkit::scaling::ScaleFactor;
    use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant};
    use hex_toolkit::widget_object::OwnedWidget;
    let dlg = FontChooserDialog::new(None, None, default_font_map()).unwrap();
    let window = dlg.window();
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = window.environment().style_environment();
    let engine = StyleEngine::new(Theme::for_variant(ThemeVariant::Light));
    let _binding = engine.bind_screen(&env, &screen);
    let mut widgets = vec![OwnedWidget::new(window.clone())];
    while let Some(w) = widgets.pop() {
        w.widget_state()
            .get_style_context()
            .unwrap()
            .set_screen(Some(&screen), Some(&env));
        widgets.extend(w.all_children().unwrap());
    }
    window.widget().show_all().unwrap();
    let default = window.default_size();
    let (min, _) = window.widget().get_preferred_size().unwrap();
    assert!(
        min.width <= default.width && min.height <= default.height,
        "{min:?} versus {default:?}"
    );
    for (width, height) in [
        (default.width, default.height),
        (664, 526),
        (min.width, min.height),
        (800, 640),
    ] {
        for scale in [1, 2] {
            let surface = window
                .render_offscreen_surface(
                    width as u32,
                    height as u32,
                    ScaleFactor::new(scale, 1).unwrap(),
                )
                .unwrap();
            let title = window.titlebar().unwrap().widget_state().allocation();
            let search = dlg.search_entry().widget().allocation();
            let preview = dlg.preview_entry().widget().allocation();
            let select = dlg
                .dialog()
                .get_widget_for_response(ResponseId::OK)
                .unwrap()
                .widget_state()
                .allocation();
            let cancel = dlg.cancel_button().widget().allocation();
            let columns = [dlg.family_list(), dlg.style_list(), dlg.size_list()]
                .map(|list| list.widget().container_parent().unwrap().allocation());
            assert!(
                search.x > 0
                    && search.y >= title.y + title.height + 16
                    && search.x * 2 + search.width == width,
                "{search:?}"
            );
            assert_eq!((preview.x, preview.width), (search.x, search.width));
            assert_eq!(columns[0].x, search.x);
            let mut x = search.x;
            for col in columns {
                assert!(
                    col.x >= x
                        && col.y > search.y + search.height
                        && col.y + col.height < preview.y,
                    "{col:?} {search:?} {preview:?}"
                );
                // The window gradient must remain visible outside all four arcs.
                let pixel = |x: i32, y: i32| {
                    surface.pixels()[((y * width * scale as i32 + x) * scale as i32) as usize]
                };
                for edge in [col.y, col.y + col.height - 1] {
                    let outside = pixel(col.x - 2, edge);
                    assert_eq!(pixel(col.x, edge), outside);
                    assert_eq!(pixel(col.x + col.width - 1, edge), outside);
                    assert_ne!(pixel(col.x + col.width / 2, edge), outside);
                }
                x = col.x + col.width;
            }
            assert_eq!(x, width - search.x);
            assert!(preview.y + preview.height < select.y && select.x + select.width < cancel.x);
            assert!(
                cancel.x + cancel.width <= width - search.x && cancel.y + cancel.height < height
            );
        }
    }
    window.widget().destroy();
}

#[test]
fn dismissed_dialog_restores_selection_even_after_a_search() {
    let dlg = FontChooserDialog::new(None, None, map()).unwrap();
    for response in [
        ResponseId::CANCEL,
        ResponseId::DELETE_EVENT,
        ResponseId::CLOSE,
    ] {
        dlg.set_font("Alpha 12").unwrap();
        dlg.window().widget().show_all().unwrap();
        dlg.set_font("Beta Bold 18").unwrap();
        let search = dlg.search_entry();
        search.entry().set_text("Beta").unwrap();
        search.advance(u64::MAX).unwrap();
        dlg.dialog().response(response).unwrap();
        assert_eq!(dlg.get_font().as_deref(), Some("Alpha 12"));
        dlg.window().widget().hide().unwrap();
    }
    dlg.window().widget().destroy();
}

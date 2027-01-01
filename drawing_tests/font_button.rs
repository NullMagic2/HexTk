use hex_toolkit::{
    FontButton,
    dialog::ResponseId,
    font_chooser::{FontButtonProperty as P, FontButtonValue as V},
    system_fonts::default_font_map,
    text_attributes::{TEXT_FONT_SCALE, TextFontStyle, TextTagValue},
};
use std::{cell::Cell, rc::Rc};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn specimen_and_caption_are_independent() -> Result {
    let b = FontButton::new(default_font_map())?;
    b.set_font_name("Noto Serif Italic 8")?;
    assert_eq!(b.preview_label().text(), "The quick brown fox");
    assert_eq!(b.widget().get_accessible()?.get_name().as_deref(), Some("Noto Serif Italic, 8 pt"));
    assert_eq!(b.font_label().text(), "Noto Serif Italic,");
    assert_eq!(b.size_label().text(), "8 pt");
    let preview = || {
        let attrs = b.preview_label().attributes().unwrap();
        let tag = &attrs.entries()[0].style;
        let TextTagValue::FontDescription(Some(font)) = tag.get_property("font-desc").unwrap() else {
            panic!()
        };
        font.description
    };
    assert_eq!(preview().style, TextFontStyle::Italic);
    assert_eq!(preview().family.as_deref(), Some("Noto Serif"));
    assert!(preview().size > 8 * TEXT_FONT_SCALE);
    b.set_property(P::UseSize, V::Boolean(true))?;
    assert_eq!(preview().size, 8 * TEXT_FONT_SCALE);
    b.set_font_name("Noto Serif Bold 12.5px")?;
    assert_eq!(b.size_label().text(), "12.5 px");
    assert!(preview().absolute_size);
    assert_eq!(preview().weight, 700);
    b.set_property(P::ShowStyle, V::Boolean(false))?;
    assert_eq!(b.font_label().text(), "Noto Serif,");
    b.set_property(P::ShowSize, V::Boolean(false))?;
    b.widget().show_all()?;
    assert!(!b.size_label().widget().is_visible());
    assert_eq!(b.font_label().text(), "Noto Serif");
    assert_eq!(preview().weight, 700);
    Ok(())
}

#[test]
fn dialog_only_commits_on_selection() -> Result {
    let b = FontButton::new(default_font_map())?;
    b.set_font_name("Noto Serif Italic 8")?;
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    b.connect_property_changed(move |p| {
        if *p == P::FontName {
            count.set(count.get() + 1);
        }
    });
    let d = b.open_dialog()?;
    d.set_font("Noto Serif Bold 12")?;
    d.dialog().response(ResponseId::CANCEL)?;
    assert_eq!(b.font_name(), "Noto Serif Italic 8");
    assert_eq!(changes.get(), 0);
    let d = b.open_dialog()?;
    assert_eq!(d.font(), "Noto Serif Italic 8");
    d.set_font("Noto Serif Bold 12")?;
    d.dialog().response(ResponseId::OK)?;
    assert_eq!(b.font_name(), "Noto Serif Bold 12");
    assert_eq!(changes.get(), 1);
    b.set_font_name("Noto Serif Bold 12")?;
    assert_eq!(changes.get(), 1);
    b.widget().destroy();
    assert!(d.window().widget().is_destroyed());
    Ok(())
}

#[test]
fn public_chooser_tracks_the_committed_selection() -> Result {
    let b = FontButton::new(default_font_map())?;
    b.set_font_name("Noto Serif Italic 8")?;
    let chooser = b.chooser();
    assert_eq!(chooser.font(), b.font_name());
    chooser.set_font("Noto Serif Bold 12")?;
    assert_eq!(b.font_name(), "Noto Serif Bold 12");
    b.set_font_name("Noto Serif 14")?;
    assert_eq!(chooser.font(), "Noto Serif 14");
    b.widget().destroy();
    assert!(chooser.widget().is_destroyed());
    Ok(())
}

#[test]
#[ignore = "requires a native display"]
fn clicking_maps_the_chooser_on_the_parent_display() -> Result {
    use hex_toolkit::{
        GdkNativeDisplayManager, OwnedWidget, Window, application::ApplicationRuntime,
        toolkit_init::GtkInitialization,
    };
    use std::time::{Duration, Instant};
    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    assert!(runtime.context().wait_future(init.init_check(&mut vec!["font-test".into()]), timeout)?);
    let win = Window::with_environment(&runtime.window_environment())?;
    let b = FontButton::new(default_font_map())?;
    win.set_child(Some(&OwnedWidget::new(b.clone())))?;
    let wait_for_map = |window: &Window| {
        let start = Instant::now();
        while !window.widget().get_mapped() {
            assert!(start.elapsed() < timeout, "map failed {:?}", window.take_native_error());
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    win.widget().show_all()?;
    wait_for_map(&win);
    let d = b.open_dialog()?;
    wait_for_map(&d.window());
    d.dialog().response(ResponseId::CANCEL)?;
    assert!(!d.window().widget().is_visible());
    let painted = Rc::new(Cell::new(false));
    let seen = painted.clone();
    d.window().widget().connect_draw(move |_| {
        seen.set(true);
        false
    })?;
    b.button().clicked()?;
    wait_for_map(&d.window());
    let start = Instant::now();
    while !painted.get() {
        assert!(start.elapsed() < timeout, "chooser reopened without painting");
        runtime.main_loop().main_iteration_do(false).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(d.window().widget().is_visible());
    d.dialog().response(ResponseId::CANCEL)?;
    win.widget().destroy();
    Ok(())
}

#[test]
fn opentype_page_is_built_only_when_enabled_and_reused() {
    use hex_toolkit::{OwnedWidget, font_chooser::{FontChooserLevel, FontChooserProperty as P, FontChooserValue as V}};
    let button = FontButton::new(default_font_map()).unwrap();
    let dialog = button.open_dialog().unwrap();
    let c = &*dialog;
    let body = OwnedWidget::new(c.clone());
    assert_eq!(body.all_children().unwrap().len(), 1);
    let V::TweakAction(action) = c.property(P::TweakAction) else { panic!() };
    assert!(!action.enabled());
    c.set_property(P::PreviewText, V::Text("A sample".into())).unwrap();
    let advanced = FontChooserLevel::DEFAULT.union(FontChooserLevel::FEATURES);
    for _ in 0..2 {
        c.set_property(P::Level, V::Level(advanced)).unwrap();
        assert_eq!(body.all_children().unwrap().len(), 2);
        if action.enabled() {
            assert!(action.activate().unwrap());
            assert!(action.state());
        }
        c.set_property(P::Level, V::Level(FontChooserLevel::DEFAULT)).unwrap();
        assert!(!action.enabled() && !action.state());
        assert!(c.family_list().widget().is_visible());
        assert_eq!(c.preview_entry().editable().text(), "A sample");
    }
    button.widget().destroy();
}

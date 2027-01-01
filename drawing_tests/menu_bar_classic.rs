//! Integration tests for HexTk Classic MenuBar and cascading submenus.

#![deny(unsafe_code)]

use hex_toolkit::accelerator::{ACCEL_CONTROL, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy};
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::keysym::keyval_from_name;
use hex_toolkit::menu::{
    Menu, MenuBar, MenuDirection, MenuEnvironment, MenuItem, MenuProperty, MenuPropertyValue,
    SeparatorMenuItem,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{StyleEngine, Theme, set_theme};
use hex_toolkit::widget::{WidgetDrawContext, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn bind_tree(obj: &OwnedWidget, screen: &GdkScreen, env: &hex_toolkit::style_context::StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for c in children {
            bind_tree(&c, screen, env);
        }
    }
}

fn build_fixture() -> (Window, MenuBar, MenuItem, Menu, MenuItem, MenuItem, Menu, MenuItem, MenuItem, StyleEngine) {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    let win = Window::new();
    let accel_group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    win.add_accel_group(&accel_group).unwrap();
    let env = MenuEnvironment::default();
    env.set_popup_delay_milliseconds(0);

    let bar = MenuBar::new(&env);
    let file_h = MenuItem::new_with_mnemonic("_File").unwrap();
    let edit_h = MenuItem::new_with_mnemonic("_Edit").unwrap();
    let file_menu = Menu::new(&env).unwrap();
    file_menu.set_accel_group(Some(accel_group)).unwrap();
    let edit_menu = Menu::new(&env).unwrap();
    edit_menu.shell().append(&MenuItem::new_with_label("Undo").unwrap()).unwrap();

    let new_item = MenuItem::new_with_label("New").unwrap();
    let _ = env.accelerator_map().add_entry("<Test>/File/New", AcceleratorKey { keyval: keyval_from_name("n"), modifiers: ACCEL_CONTROL });
    new_item.set_accel_path(Some("<Test>/File/New")).unwrap();
    let open_item = MenuItem::new_with_label("Open…").unwrap();
    let recent_item = MenuItem::new_with_label("Recent files").unwrap();
    let sep = SeparatorMenuItem::new().unwrap().menu_item();
    let disabled_item = MenuItem::new_with_label("Disabled").unwrap();
    disabled_item.widget().set_sensitive(false).unwrap();
    let save_item = MenuItem::new_with_label("Save").unwrap();

    let recent_menu = Menu::new(&env).unwrap();
    let doc1 = MenuItem::new_with_label("Draft 03.txt").unwrap();
    let doc2 = MenuItem::new_with_label("Meeting notes.odt").unwrap();
    let clear_item = MenuItem::new_with_label("Clear recent files").unwrap();
    recent_menu.shell().append(&doc1).unwrap();
    recent_menu.shell().append(&doc2).unwrap();
    recent_menu.shell().append(&SeparatorMenuItem::new().unwrap().menu_item()).unwrap();
    recent_menu.shell().append(&clear_item).unwrap();

    recent_item.set_submenu(Some(&recent_menu)).unwrap();
    file_menu.shell().append(&new_item).unwrap();
    file_menu.shell().append(&open_item).unwrap();
    file_menu.shell().append(&recent_item).unwrap();
    file_menu.shell().append(&sep).unwrap();
    file_menu.shell().append(&disabled_item).unwrap();
    file_menu.shell().append(&save_item).unwrap();
    file_h.set_submenu(Some(&file_menu)).unwrap();
    edit_h.set_submenu(Some(&edit_menu)).unwrap();
    bar.shell().append(&file_h).unwrap();
    bar.shell().append(&edit_h).unwrap();

    win.set_child(Some(&OwnedWidget::new(bar.clone()))).unwrap();
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let senv = win.environment().style_environment();
    let engine = StyleEngine::new(Theme::light());
    let _b = engine.bind_screen(&senv, &screen);
    bind_tree(&OwnedWidget::new(win.clone()), &screen, &senv);
    bind_tree(&OwnedWidget::new(file_menu.clone()), &screen, &senv);
    bind_tree(&OwnedWidget::new(recent_menu.clone()), &screen, &senv);
    win.widget().show_all().unwrap();
    file_menu.widget().show_all().unwrap();
    recent_menu.widget().show_all().unwrap();
    bar.allocate(GdkRectangle { x: 0, y: 0, width: 640, height: 36 }, -1).unwrap();
    let (_, fnat) = file_menu.widget().get_preferred_size().unwrap();
    file_menu.allocate(GdkRectangle { x: 0, y: 0, width: fnat.width, height: fnat.height }, -1).unwrap();
    let (_, rnat) = recent_menu.widget().get_preferred_size().unwrap();
    recent_menu.allocate(GdkRectangle { x: 0, y: 0, width: rnat.width, height: rnat.height }, -1).unwrap();

    (win, bar, file_h, file_menu, open_item, recent_item, recent_menu, doc1, clear_item, engine)
}

#[test]
fn arrow_slot_is_reserved_and_hidden_only_while_child_mapped() {
    let (_win, _bar, _fh, file_menu, _open, recent_item, recent_menu, _doc1, _clear, _eng) = build_fixture();
    let (_, w_closed) = file_menu.widget().get_preferred_size().unwrap();

    // In headless mode without a native display, select_item attempts to popup_submenu immediately;
    // select_item still updates selection state before reporting missing native popup.
    let _ = file_menu.shell().select_item(&recent_item);
    recent_menu.widget().set_visible(false).unwrap();
    recent_menu.widget().set_mapped(false).unwrap();
    assert_eq!(file_menu.shell().get_selected_item().unwrap().id(), recent_item.id());

    if let Some(t) = file_menu.toplevel() {
        t.widget().show_all().unwrap();
        let _ = t.widget().set_mapped(true);
    }
    file_menu.widget().set_mapped(true).unwrap();
    for it in file_menu.shell().items() {
        let _ = it.widget().set_mapped(true);
    }
    let dims = PixelDimensions::new(w_closed.width as u32, w_closed.height as u32).unwrap();
    let render_menu = || {
        let surf = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
        let ctx = WidgetDrawContext::new(surf.clone(), dims.bounds());
        file_menu.widget().draw_checked(&ctx).unwrap();
        surf.borrow().pixels().to_vec()
    };
    let pixels_with_arrow = render_menu();
    assert!(pixels_with_arrow.iter().any(|p| p.alpha > 0), "menu must draw visible pixels");

    recent_menu.widget().set_visible(true).unwrap();
    recent_menu.widget().set_mapped(true).unwrap();
    let (_, w_open) = file_menu.widget().get_preferred_size().unwrap();
    assert_eq!(w_closed, w_open, "parent menu dimensions must not shift when child maps");
    let pixels_without_arrow = render_menu();
    assert_ne!(pixels_with_arrow, pixels_without_arrow, "arrow must hide while child is mapped");

    recent_menu.popdown().unwrap();
    recent_menu.widget().set_mapped(false).unwrap();
    let pixels_restored = render_menu();
    assert_eq!(pixels_with_arrow, pixels_restored, "arrow must restore identically on dismissal");
}

#[test]
fn separator_disabled_skipping_sibling_switch_and_single_action_dispatch() {
    let (_win, bar, file_h, file_menu, _open, recent_item, _recent_menu, _doc1, clear_item, _eng) = build_fixture();
    let fired = Rc::new(Cell::new(0usize));
    let f = fired.clone();
    clear_item.connect_activate(move |_| f.set(f.get() + 1));

    // Selecting File marks heading selected; switching to Edit deselects File.
    let _ = bar.shell().select_item(&file_h);
    assert_eq!(bar.shell().get_selected_item().unwrap().id(), file_h.id());
    let edit_h = bar.shell().items()[1].clone();
    let _ = bar.shell().select_item(&edit_h);
    assert_eq!(bar.shell().get_selected_item().unwrap().id(), edit_h.id());
    assert!(!file_h.widget().get_state_flags().contains(WidgetStateFlags::SELECTED));

    // Separator and disabled rows are skipped when moving down from Recent files.
    let _ = file_menu.shell().select_item(&recent_item);
    file_menu.shell().move_current(MenuDirection::Next).unwrap();
    assert_eq!(file_menu.shell().get_selected_item().unwrap().get_label().unwrap().as_deref(), Some("Save"));

    // Action fires exactly once.
    clear_item.activate().unwrap();
    assert_eq!(fired.get(), 1);
}

#[test]
fn submenu_overlap_vertical_alignment_and_scales_100_to_200() {
    let (_win, _bar, _fh, file_menu, _open, recent_item, recent_menu, _doc1, _clear, _eng) = build_fixture();
    let _ = file_menu.shell().select_item(&recent_item);
    let dx = match recent_menu.property(MenuProperty::RectAnchorDx).unwrap() {
        MenuPropertyValue::Integer(v) => v,
        _ => 0,
    };
    let dy = match recent_menu.property(MenuProperty::RectAnchorDy).unwrap() {
        MenuPropertyValue::Integer(v) => v,
        _ => 0,
    };
    assert!(dx <= 7, "submenu must overlap or contact parent frame, got dx={dx}");
    assert!(dy <= 0 && dy >= -24, "submenu must align first row center vertically, got dy={dy}");

    for variant in [Theme::light(), Theme::dark()] {
        set_theme(variant);
        for (n, d) in [(1, 1), (5, 4), (3, 2), (7, 4), (2, 1)] {
            let scale = ScaleFactor::new(n, d).unwrap();
            let dims = PixelDimensions::new(640 * n / d, 320 * n / d).unwrap();
            let surf = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
            let ctx = WidgetDrawContext::new(surf, PixelRect::new(0, 0, 640, 320).unwrap()).with_scale(scale).unwrap();
            file_menu.widget().draw_checked(&ctx).unwrap();
        }
    }
    assert!(file_menu.widget().attached_frame_clock().is_none(), "idle menu must not attach frame clock");
}

#[test]
fn shortcut_damage_skips_other_rows_and_the_command_caption() {
    use hex_toolkit::{AcceleratorLabelStyle, theme::AccentColor};

    let (_win, _bar, _fh, menu, _, _, _sub, _, _, _engine) = build_fixture();
    let items = menu.shell().items();
    let label = items[0].accelerator_label().unwrap();
    let rows = Rc::new(RefCell::new(Vec::new()));
    let captions = Rc::new(Cell::new(0));
    for (index, row) in items.iter().enumerate() {
        let seen = rows.clone();
        row.widget().connect_draw(move |_| {
            seen.borrow_mut().push(index);
            false
        }).unwrap();
    }
    let seen = captions.clone();
    label.label().widget().connect_draw(move |_| {
        seen.set(seen.get() + 1);
        false
    }).unwrap();
    if let Some(t) = menu.toplevel() {
        t.widget().show_all().unwrap();
        t.widget().set_mapped(true).unwrap();
    }
    fn map_tree(obj: &OwnedWidget) {
        obj.widget_state().set_mapped(true).unwrap();
        for child in obj.all_children().unwrap() { map_tree(&child); }
    }
    map_tree(&OwnedWidget::new(menu.clone()));
    menu.shell().select_item(&items[0]).unwrap();
    for style in [AcceleratorLabelStyle::Segmented, AcceleratorLabelStyle::AccentKey] {
        label.set_style(style).unwrap();
        label.set_key_accent(None).unwrap();
        let (_, nat) = menu.widget().get_preferred_size().unwrap();
        menu.allocate(GdkRectangle { x: 0, y: 0, width: nat.width, height: nat.height }, -1).unwrap();
        let dims = PixelDimensions::new(nat.width as u32, nat.height as u32).unwrap();
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
        let draw = |clip| {
            menu.widget().draw_checked(&WidgetDrawContext::new(pixels.clone(), clip)).unwrap();
        };
        draw(dims.bounds());
        assert!(captions.replace(0) > 0);
        rows.take();
        let row = items[0].widget().allocation();
        let inset = (nat.width - row.width) / 2;
        let keys = items[0].button().get_child().unwrap().all_children().unwrap();
        let first = keys[1].widget_state().allocation();
        let last = keys.last().unwrap().widget_state().allocation();
        let left = if style == AcceleratorLabelStyle::Segmented { first.x } else { last.x };
        let region = PixelRect::new((inset + left).into(), (inset + last.y).into(),
            (last.x + last.width - left) as u32, last.height as u32).unwrap();
        label.set_key_accent(Some(AccentColor::TEAL)).unwrap();
        draw(region);
        assert_eq!(&*rows.borrow(), &[0]);
        assert_eq!(captions.get(), 0);
        let partial = pixels.borrow().pixels().to_vec();
        *pixels.borrow_mut() = CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap();
        draw(dims.bounds());
        assert!(pixels.borrow().pixels() == partial, "partial repaint differs for {style:?}");
    }
}

#[test]
fn shortcut_label_aligns_chords_and_preserves_alternatives() -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{ShortcutLabel, AcceleratorLabelStyle::*};
    let label = ShortcutLabel::new(Some("<Control>c"), AcceleratorPolicy::default())?;
    let object = OwnedWidget::new(label.clone());
    object.show_all()?;
    assert_eq!(label.style(), Segmented);
    for style in [Segmented, AccentKey] {
        label.set_style(style)?;
        for (text, groups) in [
            ("<Control>c", 1), ("<Shift><Control>s", 1), ("F3 <Control>g", 3),
            ("<Alt>1...9", 3), ("<Control>k+<Control>c", 2), ("a&b", 3), ("plus", 1),
        ] {
            label.set_accelerator(Some(text))?;
            label.widget().get_preferred_size()?;
            label.widget().size_allocate(GdkRectangle { x: 10, y: 0, width: 220, height: 26 })?;
            let children = object.all_children()?;
            assert_eq!(children.len(), groups, "{text}");
            let keys = children.last().unwrap().all_children()?;
            let last = keys.last().unwrap().widget_state().allocation();
            assert_eq!(last.x + last.width, 230, "{text} {style:?} {last:?}");
            assert!(last.width >= 26);
        }
    }
    assert!(label.set_accelerator(Some("<NotAModifier>c")).is_err());
    assert_eq!(label.get_accelerator().as_deref(), Some("plus"));
    label.set_style(Hidden)?;
    assert!(object.all_children()?.is_empty());
    label.set_style(Segmented)?;
    assert_eq!(object.all_children()?.len(), 1);
    label.set_accelerator(None)?;
    assert!(object.all_children()?.is_empty());
    Ok(())
}

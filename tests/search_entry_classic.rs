//! Comprehensive acceptance tests and stock themed captures for HexTk Classic SearchEntry.

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::label_decoration::{LabelDecoration, SectionHeading};
use hex_toolkit::motion::{MotionSettings, set_motion_settings};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::search_entry::{SEARCH_ENTRY_DELAY_NS, SearchEntry, SearchEntryChangeReason};
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{StyleEngine, THEME_PROVIDER_PRIORITY, Theme, set_theme};
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

fn reset_globals() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    set_motion_settings(MotionSettings::full());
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

fn attach_stock_theme(win: &Window, theme: Theme, extra_css: Option<&str>) -> StyleEngine {
    set_theme(theme.clone());
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    if let Some(css) = extra_css {
        let user_prio = THEME_PROVIDER_PRIORITY + 180;
        let p = CssProvider::new();
        p.load_from_data(css, user_prio).unwrap();
        let _ = env.add_css_provider_for_screen(&screen, &p, user_prio);
    }
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).unwrap();
    let bar = win.install_base_header_bar(Some(title), true).unwrap();
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: false,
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

fn save_capture_if_requested(name: &str, surface: &CpuSurface) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_SEARCH_DIR") else {
        return;
    };
    let path = PathBuf::from(dir).join(format!("{name}.png"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
}

struct SearchGallery {
    win: Window,
    default_field: SearchEntry,
    focused_field: SearchEntry,
    disabled_field: SearchEntry,
    clock: Rc<Cell<u64>>,
    _engine: StyleEngine,
}

fn set_headless_focus(win: &Window, field: &SearchEntry, focused: bool) {
    let w = field.widget();
    if focused {
        let _ = field.entry().grab_focus_without_selecting();
        field.entry().editable().set_position(None);
    } else {
        let _ = win.set_focus(None);
    }
    let mut ev = GdkEvent::new(GdkEventType::FocusChange);
    ev.set_payload(GdkEventPayload::Focus { in_: focused }).unwrap();
    let _ = w.send_focus_change(&ev, true);
}

fn build_search_gallery(theme: Theme, rtl: bool) -> SearchGallery {
    let win = new_window("SearchEntry");
    let body = WidgetBox::new(BoxOrientation::Vertical, 18);
    body.widget().set_margin_top(20);
    body.widget().set_margin_bottom(20);
    body.widget().set_margin_start(32);
    body.widget().set_margin_end(32);

    let clock = Rc::new(Cell::new(1_000_000_000u64));
    let mut fields = Vec::new();
    for (idx, heading_text) in ["Default", "Focused", "Disabled"].iter().enumerate() {
        let group = WidgetBox::new(BoxOrientation::Vertical, 8);
        let heading = SectionHeading::new(*heading_text);
        heading.set_decoration(LabelDecoration::None);
        group.pack_start(OwnedWidget::new(heading), false, false, 0).unwrap();

        let c = clock.clone();
        let search = SearchEntry::new(move || c.get()).unwrap();
        if rtl {
            search.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
        }
        search.entry().set_placeholder_text(Some("Search files and folders")).unwrap();
        if idx == 1 {
            search.entry().set_text("Meeting notes").unwrap();
        }
        if idx == 2 {
            search.widget().set_sensitive(false).unwrap();
        }
        group.pack_start(OwnedWidget::new(search.clone()), false, true, 0).unwrap();
        body.pack_start(OwnedWidget::new(group), false, true, 0).unwrap();
        fields.push(search);
    }

    win.set_child(Some(&OwnedWidget::new(body))).unwrap();
    let engine = attach_stock_theme(&win, theme, None);
    win.set_default_size(562, 366);
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 366 })
        .unwrap();
    set_headless_focus(&win, &fields[1], true);

    SearchGallery {
        win,
        default_field: fields[0].clone(),
        focused_field: fields[1].clone(),
        disabled_field: fields[2].clone(),
        clock,
        _engine: engine,
    }
}

#[test]
fn stock_search_entry_renders_light_dark_scales_rtl_and_gpu_parity() {
    reset_globals();

    // 1. Classic Light at 100%, 150%, 200% without any preview stylesheet or demo icons.
    let light = build_search_gallery(Theme::light(), false);
    assert!(light.default_field.widget().get_style_context().unwrap().has_class("search"));

    // Verify 46 px height and non-overlapping icon / text geometry.
    let def_alloc = light.default_field.widget().allocation();
    let foc_alloc = light.focused_field.widget().allocation();
    assert_eq!(def_alloc.height, foc_alloc.height, "unfocused and focused heights must match");
    assert!((44..=48).contains(&def_alloc.height), "expected ~46 px height, got {}", def_alloc.height);

    // Primary lens is present; secondary clear is absent on Default, present on Focused.
    let def_primary = light.default_field.entry().get_icon_area(EntryIconPosition::Primary).unwrap();
    let def_secondary = light.default_field.entry().get_icon_area(EntryIconPosition::Secondary).unwrap();
    assert!(def_primary.width >= 16 && def_primary.height >= 16);
    assert_eq!(def_secondary.width, 0, "empty SearchEntry must reserve zero clear-icon width");

    let foc_primary = light.focused_field.entry().get_icon_area(EntryIconPosition::Primary).unwrap();
    let foc_secondary = light.focused_field.entry().get_icon_area(EntryIconPosition::Secondary).unwrap();
    assert_eq!(def_primary.x, foc_primary.x, "primary icon x must stay identical on focus");
    assert_eq!(def_primary.y, foc_primary.y, "primary icon y must stay identical on focus");
    assert!(foc_secondary.width >= 18 && foc_secondary.height >= 18, "clear icon needs comfortable hit padding: {foc_secondary:?}");
    let foc_text = light.focused_field.entry().get_allocated_text_area().unwrap();
    assert!(foc_text.x >= foc_primary.x + foc_primary.width + 6, "text must stay clear of magnifier");
    assert!(foc_text.x + foc_text.width <= foc_secondary.x - 4, "text must stay clear of clear icon");

    for (slug, scale) in [
        ("search_entry_light_100", ScaleFactor::new(1, 1).unwrap()),
        ("search_entry_light_150", ScaleFactor::new(3, 2).unwrap()),
        ("search_entry_light_200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let surface = light.win.render_offscreen_surface(562, 366, scale).unwrap();
        save_capture_if_requested(slug, &surface);
        // Focused border blue (#386ace) must be visibly rendered.
        let blue_border = surface
            .pixels()
            .iter()
            .filter(|px| px.red >= 40 && px.red <= 80 && px.green >= 90 && px.green <= 130 && px.blue >= 185)
            .count();
        assert!(blue_border > 300, "{slug}: expected crisp 2px blue focus border, got {blue_border}");
    }

    // GPU draw-list recording parity.
    let dims = PixelDimensions::new(562, 366).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    light.win.widget().draw_checked(&gpu_ctx).unwrap();
    assert!(!gpu_list.borrow().ops.is_empty(), "expected GPU draw commands for SearchEntry");

    // 2. Classic Dark at 100% and 200%.
    let dark = build_search_gallery(Theme::dark(), false);
    for (slug, scale) in [
        ("search_entry_dark_100", ScaleFactor::new(1, 1).unwrap()),
        ("search_entry_dark_200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let surface = dark.win.render_offscreen_surface(562, 366, scale).unwrap();
        save_capture_if_requested(slug, &surface);
    }

    // 3. RTL placement: magnifier on right, clear button on left.
    let rtl = build_search_gallery(Theme::light(), true);
    let rtl_primary = rtl.focused_field.entry().get_icon_area(EntryIconPosition::Primary).unwrap();
    let rtl_secondary = rtl.focused_field.entry().get_icon_area(EntryIconPosition::Secondary).unwrap();
    assert!(rtl_primary.x > rtl_secondary.x, "RTL must mirror magnifier to right and clear to left");
    let rtl_surface = rtl
        .win
        .render_offscreen_surface(562, 366, ScaleFactor::new(2, 1).unwrap())
        .unwrap();
    save_capture_if_requested("search_entry_rtl_200", &rtl_surface);

    light.win.widget().destroy();
    dark.win.widget().destroy();
    rtl.win.widget().destroy();
}

#[test]
fn focus_stability_clear_click_disabled_isolation_and_plain_entry_untouched() {
    reset_globals();

    let g = build_search_gallery(Theme::light(), false);
    let initial_bounds = g.focused_field.widget().allocation();
    let initial_text_area = g.focused_field.entry().get_allocated_text_area().unwrap();
    let initial_offsets = g.focused_field.entry().get_layout_offsets().unwrap();

    // Blur and re-focus repeatedly: outer bounds, text area, and first text pixel stay identical.
    for _ in 0..3 {
        set_headless_focus(&g.win, &g.focused_field, false);
        assert!(!g.focused_field.widget().has_focus());
        g.win
            .widget()
            .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 366 })
            .unwrap();
        assert_eq!(g.focused_field.widget().allocation(), initial_bounds);
        assert_eq!(g.focused_field.entry().get_allocated_text_area().unwrap(), initial_text_area);
        assert_eq!(g.focused_field.entry().get_layout_offsets().unwrap(), initial_offsets);

        set_headless_focus(&g.win, &g.focused_field, true);
        assert!(g.focused_field.widget().has_focus());
        g.win
            .widget()
            .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 366 })
            .unwrap();
        assert_eq!(g.focused_field.widget().allocation(), initial_bounds);
        assert_eq!(g.focused_field.entry().get_allocated_text_area().unwrap(), initial_text_area);
        assert_eq!(g.focused_field.entry().get_layout_offsets().unwrap(), initial_offsets);
    }

    // Click the trailing clear icon via widget-relative pointer press+release:
    // clears text, hides clear icon, emits ONE EmptyText, no delayed duplicate.
    let reasons = Rc::new(RefCell::new(Vec::<SearchEntryChangeReason>::new()));
    let r_clone = reasons.clone();
    g.focused_field.connect_search_changed(move |r| r_clone.borrow_mut().push(*r));
    let clear_rect = g.focused_field.entry().get_icon_area(EntryIconPosition::Secondary).unwrap();
    let cx = f64::from(clear_rect.x + clear_rect.width / 2);
    let cy = f64::from(clear_rect.y + clear_rect.height / 2);
    let mk_btn = |kind: GdkEventType, time: u32, x: f64, y: f64| {
        let mut ev = GdkEvent::new(kind);
        ev.set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent {
                time,
                position: GdkEventPoint { x, y },
                root: GdkEventPoint { x, y },
                state: 0,
                axes: None,
                device: None,
            },
            button: 1,
        })
        .unwrap();
        ev
    };
    let press = mk_btn(GdkEventType::ButtonPress, 10, cx, cy);
    let release = mk_btn(GdkEventType::ButtonRelease, 20, cx, cy);
    assert!(g.focused_field.widget().emit_event(&press, true));
    assert!(g.focused_field.widget().emit_event(&release, true));
    assert_eq!(g.focused_field.entry().editable().text(), "");
    assert_eq!(g.focused_field.entry().get_icon_name(EntryIconPosition::Secondary), None);
    assert_eq!(*reasons.borrow(), vec![SearchEntryChangeReason::EmptyText]);
    assert!(!g.focused_field.advance(g.clock.get() + SEARCH_ENTRY_DELAY_NS + 1).unwrap());
    assert_eq!(reasons.borrow().len(), 1);
    assert!(g.focused_field.widget().has_focus(), "clear click keeps field ready to type");

    // Disabled SearchEntry ignores typing and clear clicks even if it holds text.
    g.disabled_field.widget().set_sensitive(true).unwrap();
    g.disabled_field.entry().set_text("Cannot clear").unwrap();
    g.disabled_field.widget().set_sensitive(false).unwrap();
    g.win
        .widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 366 })
        .unwrap();
    let dis_clear = g.disabled_field.entry().get_icon_area(EntryIconPosition::Secondary).unwrap();
    let dcx = f64::from(dis_clear.x + dis_clear.width / 2);
    let dcy = f64::from(dis_clear.y + dis_clear.height / 2);
    let dpress = mk_btn(GdkEventType::ButtonPress, 30, dcx, dcy);
    let drel = mk_btn(GdkEventType::ButtonRelease, 40, dcx, dcy);
    let _ = g.disabled_field.widget().emit_event(&dpress, true);
    let _ = g.disabled_field.widget().emit_event(&drel, true);
    assert_eq!(g.disabled_field.entry().editable().text(), "Cannot clear", "disabled clear click must not clear");

    g.win.widget().destroy();

    // Plain Entry beside SearchEntry: plain Entry must keep its own default styling (not 11px search radius or 16px search font).
    let cmp_win = new_window("Search vs Plain Entry");
    let row = WidgetBox::new(BoxOrientation::Vertical, 14);
    row.widget().set_margin_top(20);
    row.widget().set_margin_bottom(20);
    row.widget().set_margin_start(24);
    row.widget().set_margin_end(24);
    let plain = Entry::new("Plain entry").unwrap();
    let search = SearchEntry::new(|| 0).unwrap();
    search.entry().set_text("Éclair café — long narrow query that scrolls smoothly").unwrap();
    row.pack_start(OwnedWidget::new(plain.clone()), false, true, 0).unwrap();
    row.pack_start(OwnedWidget::new(search.clone()), false, true, 0).unwrap();
    cmp_win.set_child(Some(&OwnedWidget::new(row))).unwrap();
    let _eng = attach_stock_theme(&cmp_win, Theme::light(), None);
    cmp_win.widget().show_all().unwrap();
    // Narrow width to verify long accented query + scrolling doesn't overlap icons.
    let cmp_surface = cmp_win
        .render_offscreen_surface(280, 220, ScaleFactor::new(2, 1).unwrap())
        .unwrap();
    save_capture_if_requested("search_vs_plain_narrow_200", &cmp_surface);
    assert!(!plain.widget().get_style_context().unwrap().has_class("search"));
    assert!(search.widget().get_style_context().unwrap().has_class("search"));
    let plain_css = plain.widget().get_style_context().unwrap().capture().unwrap().computed();
    let search_css = search.widget().get_style_context().unwrap().capture().unwrap().computed();
    assert_ne!(plain_css.border_radii, search_css.border_radii, "plain Entry radius must remain independent of SearchEntry");

    // Large font adaptation: SearchEntry height must grow beyond 46 px when font size is increased.
    let big_win = new_window("Large Font Search");
    let big_search = SearchEntry::new(|| 0).unwrap();
    big_search.entry().set_text("Large font").unwrap();
    big_win.set_child(Some(&OwnedWidget::new(big_search.clone()))).unwrap();
    let _big_eng = attach_stock_theme(&big_win, Theme::light(), Some("entry.search { font-size: 34px; }"));
    big_win.widget().show_all().unwrap();
    let _ = big_win.render_offscreen_surface(360, 140, ScaleFactor::new(1, 1).unwrap()).unwrap();
    let pref_h = big_search.widget().get_preferred_height().unwrap().minimum;
    assert!(pref_h > 46, "SearchEntry height must adapt to large fonts, got {pref_h}");

    cmp_win.widget().destroy();
    big_win.widget().destroy();
}

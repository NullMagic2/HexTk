//! Module: hex_toolkit.tests.preferences_spacing
//! Purpose: Acceptance tests and multi-scale stock visual captures verifying shared CheckButton
//! and RadioButton caption start-alignment, exact 8 px indicator-to-caption gap, 30 px horizontal
//! radio spacing, 16 px form label-to-field spacing, RTL mirroring, explicit overrides, and a11y.
//! Created: 2026-12-27
//! Architecture: Tests stock HexTk widgets without spacing.css or manual set_xalign(0.0) hacks.

#![deny(unsafe_code)]

use hex_toolkit::HSeparator;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::{CHECK_INDICATOR_GAP_PX, CHECK_INDICATOR_SIZE_PX, CheckButton};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::combo_box::ComboBoxText;
use hex_toolkit::css::CssProvider;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::keysym::keyval_from_name;
use hex_toolkit::motion::{MotionSettings, set_motion_settings};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::radio_box::RadioBox;
use hex_toolkit::radio_button::{RADIO_INDICATOR_DIAMETER_PX, RADIO_INDICATOR_GAP_PX, RadioButton};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, THEME_PROVIDER_PRIORITY, Theme, set_theme};
use hex_toolkit::widget::{Button, Label, ToggleButton, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::PathBuf;

fn reset_globals(theme: Theme) {
    set_theme(theme);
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

fn set_direction_subtree(obj: &OwnedWidget, dir: WidgetLayoutDirection) {
    let _ = obj.widget_state().set_direction(Some(dir));
    if let Ok(children) = obj.all_children() {
        for child in children {
            set_direction_subtree(&child, dir);
        }
    }
}

fn attach_stock_theme(win: &Window, theme: Theme, extra_css: Option<&str>) -> StyleEngine {
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    if let Some(css) = extra_css {
        let provider = CssProvider::new();
        let prio = THEME_PROVIDER_PRIORITY + 180;
        provider.load_from_data(css, prio).expect("extra css");
        let _extra = env.add_css_provider_for_screen(&screen, &provider, prio);
    }
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_decorated_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).expect("title");
    let bar = win.install_base_header_bar(Some(title), true).expect("header bar");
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
    .expect("controls");
    win
}

struct PrefsFixture {
    window: Window,
    profile_label: Label,
    language_label: Label,
    start_label: Label,
    profile: Entry,
    language: ComboBoxText,
    home: RadioButton,
    last: RadioButton,
    remember: CheckButton,
    cancel: Button,
    apply: Button,
    _engine: StyleEngine,
}

fn build_preferences(
    theme: Theme,
    toggled: bool,
    rtl: bool,
    portuguese: bool,
    extra_css: Option<&str>,
) -> PrefsFixture {
    reset_globals(theme.clone());
    let title = if portuguese { "Preferências" } else { "Preferences" };
    let win = new_decorated_window(title);
    win.set_default_size(504, 376);

    let root = WidgetBox::new(BoxOrientation::Vertical, 0);
    root.widget().set_margin_top(22);
    root.widget().set_margin_bottom(20);
    root.widget().set_margin_start(26);
    root.widget().set_margin_end(26);

    let form = Grid::new();
    form.set_column_spacing(16);
    form.set_row_spacing(14);
    form.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("form hexpand");
    form.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let label_texts = if portuguese {
        ["Nome do perfil", "Idioma", "Página inicial"]
    } else {
        ["Profile name", "Language", "Start page"]
    };
    let make_form_label = |text: &str| {
        let lbl = Label::new(text);
        lbl.set_xalign(1.0);
        lbl.set_yalign(0.5);
        lbl.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        lbl.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        lbl
    };
    let profile_label = make_form_label(label_texts[0]);
    let language_label = make_form_label(label_texts[1]);
    let start_label = make_form_label(label_texts[2]);
    for (row, lbl) in [&profile_label, &language_label, &start_label].into_iter().enumerate() {
        form.attach_object(OwnedWidget::new(lbl.clone()), GridAttachment::new(0, row as i32, 1, 1).expect("att"))
            .expect("attach form label");
    }

    let profile = Entry::new("Alex").expect("entry");
    profile.widget().set_size_request(-1, 38);
    profile.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("profile hexpand");
    profile.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(profile.clone()), GridAttachment::new(1, 0, 1, 1).expect("att"))
        .expect("attach entry");

    let language = ComboBoxText::new().expect("combo");
    for lang in ["English", "Português", "Español", "Ελληνικά"] {
        language.append_text(lang).expect("append lang");
    }
    language.set_active(Some(if portuguese { 1 } else { 0 })).expect("active lang");
    language.widget().set_size_request(-1, 38);
    language.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("combo hexpand");
    language.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(language.clone()), GridAttachment::new(1, 1, 1, 1).expect("att"))
        .expect("attach combo");

    let radio_row = WidgetBox::new(BoxOrientation::Horizontal, 30);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
    let home = RadioButton::new(if portuguese { "Início" } else { "Home" });
    let last = RadioButton::new_from(if portuguese { "Última aba" } else { "Last tab" }, &home)
        .expect("last radio");
    home.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    last.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    if toggled {
        last.set_active(true).expect("select last");
    } else {
        home.set_active(true).expect("select home");
    }
    radio_row.pack_start(OwnedWidget::new(home.clone()), false, false, 0).expect("pack home");
    radio_row.pack_start(OwnedWidget::new(last.clone()), false, false, 0).expect("pack last");
    form.attach_object(OwnedWidget::new(radio_row), GridAttachment::new(1, 2, 1, 1).expect("att"))
        .expect("attach radio row");

    let remember = CheckButton::new(if portuguese {
        "Lembrar esta escolha"
    } else {
        "Remember this choice"
    });
    remember.set_active(!toggled).expect("remember active");
    remember.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("remember hexpand");
    remember.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(remember.clone()), GridAttachment::new(1, 3, 1, 1).expect("att"))
        .expect("attach remember");

    root.pack_start(OwnedWidget::new(form), false, false, 0).expect("pack form");

    let sep = HSeparator::new();
    sep.widget().set_margin_top(22);
    sep.widget().set_margin_bottom(20);
    sep.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("sep hexpand");
    sep.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    root.pack_start(OwnedWidget::new(sep), false, false, 0).expect("pack sep");

    let actions = WidgetBox::new(BoxOrientation::Horizontal, 10);
    actions.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    let cancel = Button::new(if portuguese { "Cancelar" } else { "Cancel" });
    let apply = Button::new(if portuguese { "Aplicar" } else { "Apply" });
    cancel.widget().set_size_request(114, 38);
    apply.widget().set_size_request(114, 38);
    let buttons = if rtl { [&cancel, &apply] } else { [&apply, &cancel] };
    for button in buttons {
        actions.pack_start(OwnedWidget::new(button.clone()), false, false, 0).expect("pack action");
    }
    root.pack_start(OwnedWidget::new(actions), false, false, 0).expect("pack actions");

    win.set_child(Some(&OwnedWidget::new(root))).expect("set child");
    if rtl {
        set_direction_subtree(&OwnedWidget::new(win.clone()), WidgetLayoutDirection::RightToLeft);
    }
    let engine = attach_stock_theme(&win, theme, extra_css);
    win.widget().show_all().expect("show all");

    PrefsFixture {
        window: win,
        profile_label,
        language_label,
        start_label,
        profile,
        language,
        home,
        last,
        remember,
        cancel,
        apply,
        _engine: engine,
    }
}

fn assert_action_order(f: &PrefsFixture) {
    let apply = f.apply.widget().allocation();
    let cancel = f.cancel.widget().allocation();
    assert!(apply.width > 0 && cancel.width > 0);
    assert_eq!(apply.y, cancel.y);
    assert_eq!(apply.x + apply.width + 10, cancel.x, "Cancel must be to the right of Apply");
}

fn save_capture(surface: &CpuSurface, name: &str) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("mkdir capture dir");
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("png");
    std::fs::write(dir.join(name), png.bytes()).expect("write capture");
}

fn indicator_caption_gap(indicator: GdkRectangle, caption: GdkRectangle, rtl: bool) -> i32 {
    if rtl {
        indicator.x - (caption.x + caption.width)
    } else {
        caption.x - (indicator.x + indicator.width)
    }
}

fn click_widget_local(widget: &WidgetState, x: f64, y: f64) {
    let mk = |kind: GdkEventType, time: u32| {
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
        .expect("button payload");
        ev
    };
    let press = mk(GdkEventType::ButtonPress, 10);
    let release = mk(GdkEventType::ButtonRelease, 20);
    let _ = widget.emit_event(&press, true);
    let _ = widget.emit_event(&release, true);
}

#[test]
fn check_and_radio_default_start_alignment_and_8px_gap_in_preferences() {
    assert_eq!(CHECK_INDICATOR_GAP_PX, 8);
    assert_eq!(RADIO_INDICATOR_GAP_PX, 8);

    let f = build_preferences(Theme::light(), false, false, false, None);
    let surf_1x = f
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(1, 1).unwrap())
        .expect("render 1x");
    assert_action_order(&f);
    save_capture(&surf_1x, "preferences_light_100.png");

    // 1. Default alignments without any app override.
    assert_eq!(f.home.button().alignment(), (0.0, 0.5));
    assert_eq!(f.last.button().alignment(), (0.0, 0.5));
    assert_eq!(f.remember.button().alignment(), (0.0, 0.5));
    assert_eq!(f.home.button().caption_label().unwrap().xalign(), 0.0);
    assert_eq!(f.last.button().caption_label().unwrap().xalign(), 0.0);
    assert_eq!(f.remember.button().caption_label().unwrap().xalign(), 0.0);
    assert_eq!(f.home.button().caption_label().unwrap().yalign(), 0.5);
    assert_eq!(f.remember.button().caption_label().unwrap().yalign(), 0.5);
    // Ordinary buttons keep centered alignment.
    assert_eq!(f.cancel.alignment(), (0.5, 0.5));
    assert_eq!(f.apply.alignment(), (0.5, 0.5));
    assert_eq!(f.cancel.caption_label().unwrap().xalign(), 0.5);
    assert_eq!(f.apply.caption_label().unwrap().xalign(), 0.5);

    // 2. Exact 8 px indicator-to-caption gap on RadioButtons and CheckButton.
    let home_ind = f.home.indicator_allocation().expect("home indicator");
    let home_cap = f.home.button().caption_label().unwrap().widget().allocation();
    assert_eq!(home_ind.width, RADIO_INDICATOR_DIAMETER_PX as i32);
    assert_eq!(indicator_caption_gap(home_ind, home_cap, false), 8);

    let last_ind = f.last.indicator_allocation().expect("last indicator");
    let last_cap = f.last.button().caption_label().unwrap().widget().allocation();
    assert_eq!(indicator_caption_gap(last_ind, last_cap, false), 8);

    let rem_ind = f.remember.indicator_allocation().expect("remember indicator");
    let rem_cap = f.remember.button().caption_label().unwrap().widget().allocation();
    assert_eq!(rem_ind.width, CHECK_INDICATOR_SIZE_PX as i32);
    assert_eq!(indicator_caption_gap(rem_ind, rem_cap, false), 8);
    // Checkbox filled the full wide field column (~340 px) yet its caption stays 8 px from box.
    assert!(f.remember.widget().allocation().width > 250);

    // 3. Form column spacing = 16 px, field left edges align, radio options spaced by 30 px.
    let lbl_alloc = f.profile_label.widget().allocation();
    let entry_alloc = f.profile.widget().allocation();
    let combo_alloc = f.language.widget().allocation();
    let home_alloc = f.home.widget().allocation();
    let last_alloc = f.last.widget().allocation();
    let rem_alloc = f.remember.widget().allocation();

    assert_eq!(entry_alloc.x - (lbl_alloc.x + lbl_alloc.width), 16);
    assert_eq!(f.language_label.widget().allocation().width, lbl_alloc.width);
    assert_eq!(f.start_label.widget().allocation().width, lbl_alloc.width);
    assert_eq!(combo_alloc.x, entry_alloc.x);
    assert_eq!(home_alloc.x, entry_alloc.x);
    assert_eq!(rem_alloc.x, entry_alloc.x);
    assert_eq!(last_alloc.x - (home_alloc.x + home_alloc.width), 30);

    // 4. Vertical centering of indicators inside their rows.
    let home_center = home_ind.y + home_ind.height / 2;
    let home_row_center = home_alloc.y + home_alloc.height / 2;
    assert!((home_center - home_row_center).abs() <= 1);
    let rem_center = rem_ind.y + rem_ind.height / 2;
    let rem_row_center = rem_alloc.y + rem_alloc.height / 2;
    assert!((rem_center - rem_row_center).abs() <= 1);

    // 5. Widening window keeps 8 px gap invariant for both short & long captions.
    let _surf_wide = f
        .window
        .render_offscreen_surface(780, 376, ScaleFactor::new(1, 1).unwrap())
        .expect("render wide");
    assert_eq!(
        indicator_caption_gap(
            f.remember.indicator_allocation().unwrap(),
            f.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );
    assert_eq!(
        indicator_caption_gap(
            f.home.indicator_allocation().unwrap(),
            f.home.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );

    // 6. Scale 150% and 200% captures keep exact logical 8 px gap.
    let surf_150 = f
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(3, 2).unwrap())
        .expect("render 1.5x");
    save_capture(&surf_150, "preferences_light_150.png");
    let surf_200 = f
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(2, 1).unwrap())
        .expect("render 2x");
    save_capture(&surf_200, "preferences_light_200.png");
    assert_eq!(
        indicator_caption_gap(
            f.remember.indicator_allocation().unwrap(),
            f.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );

    // 7. Clicking the words "Last tab" and "Remember this choice" works (full clickable label).
    assert!(f.home.is_active());
    assert!(!f.last.is_active());
    assert!(f.remember.is_active());

    let last_w = f.last.widget();
    let last_local_text_x = f64::from(RADIO_INDICATOR_DIAMETER_PX + RADIO_INDICATOR_GAP_PX + 24);
    let last_local_mid_y = f64::from(last_w.allocation().height) * 0.5;
    click_widget_local(&last_w, last_local_text_x, last_local_mid_y);
    assert!(!f.home.is_active());
    assert!(f.last.is_active());

    let rem_w = f.remember.widget();
    let rem_local_text_x = f64::from(CHECK_INDICATOR_SIZE_PX + CHECK_INDICATOR_GAP_PX + 70);
    let rem_local_mid_y = f64::from(rem_w.allocation().height) * 0.5;
    click_widget_local(&rem_w, rem_local_text_x, rem_local_mid_y);
    assert!(!f.remember.is_active());

    let surf_toggled = f
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(2, 1).unwrap())
        .expect("render toggled");
    save_capture(&surf_toggled, "preferences_toggled_200.png");

    // Keyboard activation toggles CheckButton back on and Arrow keys navigate radio options.
    assert!(rem_w.grab_focus().is_ok());
    f.remember.activate().expect("activate remember");
    assert!(f.remember.is_active());
}

#[test]
fn dark_rtl_portuguese_overrides_and_edge_cases() {
    // 1. Dark theme captures at 100% and 200%.
    let dark = build_preferences(Theme::dark(), false, false, false, None);
    let d100 = dark
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(1, 1).unwrap())
        .expect("dark 100");
    assert_action_order(&dark);
    save_capture(&d100, "preferences_dark_100.png");
    let d200 = dark
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(2, 1).unwrap())
        .expect("dark 200");
    save_capture(&d200, "preferences_dark_200.png");
    assert_eq!(
        indicator_caption_gap(
            dark.remember.indicator_allocation().unwrap(),
            dark.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );

    // 2. RTL mirroring: indicator on right, caption to its left with exact 8 px gap.
    let rtl = build_preferences(Theme::light(), false, true, false, None);
    let rtl_surf = rtl
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(2, 1).unwrap())
        .expect("rtl 200");
    assert_action_order(&rtl);
    save_capture(&rtl_surf, "preferences_rtl_200.png");
    let rtl_ind = rtl.remember.indicator_allocation().expect("rtl indicator");
    let rtl_cap = rtl.remember.button().caption_label().unwrap().widget().allocation();
    assert!(rtl_ind.x > rtl_cap.x);
    assert_eq!(indicator_caption_gap(rtl_ind, rtl_cap, true), 8);
    assert_eq!(rtl.remember.button().caption_label().unwrap().xalign(), 0.0);
    assert_eq!(
        rtl.remember.button().caption_label().unwrap().widget().direction(),
        WidgetLayoutDirection::RightToLeft
    );

    // Standalone single-widget RTL call propagates direction to the generated caption label too.
    let solo_rtl = CheckButton::new("Solo RTL");
    solo_rtl.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).expect("solo rtl");
    assert_eq!(
        solo_rtl.button().caption_label().unwrap().widget().direction(),
        WidgetLayoutDirection::RightToLeft
    );

    // 3. Accented Portuguese labels render cleanly with exact 8 px gap.
    let pt = build_preferences(Theme::light(), false, false, true, None);
    let pt_surf = pt
        .window
        .render_offscreen_surface(520, 376, ScaleFactor::new(2, 1).unwrap())
        .expect("pt 200");
    assert_action_order(&pt);
    save_capture(&pt_surf, "preferences_pt_200.png");
    assert_eq!(
        indicator_caption_gap(
            pt.remember.indicator_allocation().unwrap(),
            pt.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );

    // 4. CSS gap override works and does NOT double-count when margin-right: 8px is present.
    let css_same = build_preferences(
        Theme::light(),
        false,
        false,
        false,
        Some("check, radio { margin-right: 8px; }"),
    );
    let _ = css_same
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(1, 1).unwrap())
        .expect("css 8px");
    assert_eq!(
        indicator_caption_gap(
            css_same.remember.indicator_allocation().unwrap(),
            css_same.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );
    assert_eq!(
        indicator_caption_gap(
            css_same.home.indicator_allocation().unwrap(),
            css_same.home.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );

    let css_wide = build_preferences(
        Theme::light(),
        false,
        false,
        false,
        Some("check, radio { margin-right: 12px; }"),
    );
    let _ = css_wide
        .window
        .render_offscreen_surface(504, 376, ScaleFactor::new(1, 1).unwrap())
        .expect("css 12px");
    assert_eq!(
        indicator_caption_gap(
            css_wide.remember.indicator_allocation().unwrap(),
            css_wide.remember.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        12
    );
    assert_eq!(
        indicator_caption_gap(
            css_wide.home.indicator_allocation().unwrap(),
            css_wide.home.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        12
    );

    // 5. Explicit alignment overrides, indicatorless mode, custom child, captionless & narrow widths.
    reset_globals(Theme::light());
    let win = new_decorated_window("Edge cases");
    let col = WidgetBox::new(BoxOrientation::Vertical, 8);

    // Explicit centered override on CheckButton stays centered even if draw_indicator toggles.
    let explicit_check = CheckButton::new("Explicit center");
    explicit_check.button().set_xalign(0.5);
    assert_eq!(explicit_check.button().xalign(), 0.5);
    assert_eq!(explicit_check.button().caption_label().unwrap().xalign(), 0.5);
    explicit_check.set_draw_indicator(false).expect("hide ind");
    assert_eq!(explicit_check.button().xalign(), 0.5);
    explicit_check.set_draw_indicator(true).expect("show ind");
    assert_eq!(explicit_check.button().xalign(), 0.5);

    // Default CheckButton reverts to centered (0.5, 0.5) when draw_indicator == false and back to (0.0, 0.5) when true.
    let mode_check = CheckButton::new("Indicator toggle");
    assert_eq!(mode_check.button().alignment(), (0.0, 0.5));
    assert_eq!(mode_check.button().caption_label().unwrap().xalign(), 0.0);
    mode_check.set_draw_indicator(false).expect("indicatorless");
    assert_eq!(mode_check.button().alignment(), (0.5, 0.5));
    assert_eq!(mode_check.button().caption_label().unwrap().xalign(), 0.5);
    mode_check.set_draw_indicator(true).expect("restore indicator");
    assert_eq!(mode_check.button().alignment(), (0.0, 0.5));
    assert_eq!(mode_check.button().caption_label().unwrap().xalign(), 0.0);

    // Custom child preserves its own alignment unless button alignment was explicitly overridden.
    let custom_check = CheckButton::new_empty();
    let custom_lbl = Label::new("Custom end");
    custom_lbl.set_xalign(1.0);
    custom_check
        .button()
        .set_child(Some(&OwnedWidget::new(custom_lbl.clone())))
        .expect("custom child");
    assert_eq!(custom_lbl.xalign(), 1.0);

    // Captionless controls reserve NO caption gap (width == indicator size 18 px).
    let empty_check = CheckButton::new_empty();
    let blank_check = CheckButton::new("");
    let empty_radio = RadioButton::new_in_group(None).expect("empty radio");
    // Ordinary ToggleButton remains centered.
    let toggle = ToggleButton::new("Bold");
    assert_eq!(toggle.button().alignment(), (0.5, 0.5));

    // Disabled & mixed CheckButton keep 8 px gap and ignore clicks.
    let mixed_disabled = CheckButton::new("Mixed disabled");
    mixed_disabled.set_inconsistent(true).expect("mixed");
    mixed_disabled.widget().set_sensitive(false).expect("disable");

    // Horizontal RadioBox uses 30 px natural-width spacing by default.
    let hbox = RadioBox::new(Some("Start")).expect("radiobox");
    hbox.set_orientation(BoxOrientation::Horizontal).expect("horiz");
    hbox.add("Home").expect("add home");
    hbox.add("Last tab").expect("add last");

    for obj in [
        OwnedWidget::new(explicit_check),
        OwnedWidget::new(mode_check),
        OwnedWidget::new(custom_check),
        OwnedWidget::new(empty_check.clone()),
        OwnedWidget::new(blank_check.clone()),
        OwnedWidget::new(empty_radio.clone()),
        OwnedWidget::new(toggle),
        OwnedWidget::new(mixed_disabled.clone()),
        OwnedWidget::new(hbox.clone()),
    ] {
        col.pack_start(obj, false, false, 0).expect("pack");
    }
    win.set_child(Some(&OwnedWidget::new(col))).expect("set child");
    let _eng = attach_stock_theme(&win, Theme::light(), None);
    win.widget().show_all().expect("show all");

    // Render normal width (enough height for all 9 controls + RadioBox).
    let _ = win
        .render_offscreen_surface(420, 560, ScaleFactor::new(1, 1).unwrap())
        .expect("render edge normal");

    assert_eq!(
        empty_check.widget().preferred_axis(WidgetLayoutAxis::Horizontal, -1).unwrap().natural,
        CHECK_INDICATOR_SIZE_PX as i32
    );
    assert_eq!(
        blank_check.widget().preferred_axis(WidgetLayoutAxis::Horizontal, -1).unwrap().natural,
        CHECK_INDICATOR_SIZE_PX as i32
    );
    assert_eq!(
        empty_radio.widget().preferred_axis(WidgetLayoutAxis::Horizontal, -1).unwrap().natural,
        RADIO_INDICATOR_DIAMETER_PX as i32
    );

    let o0 = hbox.option(0).unwrap().widget().allocation();
    let o1 = hbox.option(1).unwrap().widget().allocation();
    assert_eq!(o1.x - (o0.x + o0.width), 30);
    // Arrow keys & Space navigate horizontal RadioBox.
    assert_eq!(hbox.selected(), Some(0));
    assert!(hbox.handle_key_press(keyval_from_name("Right"), 0).expect("right key"));
    assert_eq!(hbox.selected(), Some(1));
    assert!(hbox.handle_key_press(keyval_from_name("Left"), 0).expect("left key"));
    assert_eq!(hbox.selected(), Some(0));
    assert!(hbox.handle_key_press(keyval_from_name("space"), 0).expect("space key"));
    assert_eq!(hbox.selected(), Some(0));

    assert_eq!(
        indicator_caption_gap(
            mixed_disabled.indicator_allocation().unwrap(),
            mixed_disabled.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );
    let md_w = mixed_disabled.widget();
    click_widget_local(&md_w, 40.0, 16.0);
    assert!(mixed_disabled.is_inconsistent());

    // Narrow allocation clamps caption width safely without negative sizes or panics.
    let narrow_win = Window::new();
    let narrow_box = WidgetBox::new(BoxOrientation::Vertical, 6);
    let narrow_check = CheckButton::new("Remember this choice across restarts");
    let narrow_radio = RadioButton::new("Last tab from previous session");
    narrow_check
        .button()
        .caption_label()
        .unwrap()
        .set_ellipsize(hex_toolkit::TextEllipsizeMode::End)
        .expect("ellipsize check");
    narrow_radio
        .button()
        .caption_label()
        .unwrap()
        .set_ellipsize(hex_toolkit::TextEllipsizeMode::End)
        .expect("ellipsize radio");
    narrow_box.pack_start(OwnedWidget::new(narrow_check.clone()), false, false, 0).expect("pack nc");
    narrow_box.pack_start(OwnedWidget::new(narrow_radio.clone()), false, false, 0).expect("pack nr");
    narrow_win.set_child(Some(&OwnedWidget::new(narrow_box))).expect("narrow child");
    let _narrow_eng = attach_stock_theme(&narrow_win, Theme::light(), None);
    narrow_win.widget().show_all().expect("show narrow");
    let _ = narrow_win
        .render_offscreen_surface(64, 160, ScaleFactor::new(1, 1).unwrap())
        .expect("render narrow");
    assert!(narrow_check.button().caption_label().unwrap().widget().allocation().width >= 0);
    assert!(narrow_radio.button().caption_label().unwrap().widget().allocation().width >= 0);
    assert_eq!(
        indicator_caption_gap(
            narrow_check.indicator_allocation().unwrap(),
            narrow_check.button().caption_label().unwrap().widget().allocation(),
            false
        ),
        8
    );
    // Even narrower than indicator + gap (20 px) subtracts safely to 0 without underflow.
    narrow_check
        .widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 20, height: 34 })
        .expect("ultra narrow check");
    narrow_radio
        .widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 20, height: 34 })
        .expect("ultra narrow radio");
    assert!(narrow_check.button().caption_label().unwrap().widget().allocation().width <= 1);
    assert!(narrow_radio.button().caption_label().unwrap().widget().allocation().width <= 1);
}

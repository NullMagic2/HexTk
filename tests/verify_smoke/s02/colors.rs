//! Module: hex_toolkit.tests.verify_smoke.s02.colors
//! Purpose: Smoke ToggleButton, CheckButton, GdkRGBA, ColorButton, the ColorChooser interface
//! and widget, ColorChooserDialog, ColorSelection, ColorSelectionDialog and HSV.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; the chooser dialog is a
//! native toplevel parented to an Xvfb fixture window, and choosers read an in-memory settings
//! store so no test touches the user's keyfile. Notify names come from each class's own signal.

use crate::fixture::{
    NameLog, NativeFixture, OffscreenHost, bind_text_services, on_scenario_stack,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::{CheckButton, CheckButtonClass, CheckIndicatorDrawError};
use hex_toolkit::color::{GdkRgba, HsvColor, RgbProfile, hsv_to_rgb};
use hex_toolkit::color_chooser::{
    ColorButton, ColorChooser, ColorChooserClass, ColorChooserDialog, ColorChooserSettings,
    ColorControlValue, ColorPaletteHooks, ColorPaletteWithScreenHook, ColorSelection,
    ColorSelectionDialog, ColorSelectionDialogProperty, ColorSelectionDialogValue,
    DEFAULT_HSV_RING_WIDTH, DEFAULT_HSV_SIZE, Hsv, HsvMetrics,
};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::settings::SettingsRegistry;
use hex_toolkit::widget::ToggleButton;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const OPAQUE_WHITE: GdkRgba = GdkRgba::new(1.0, 1.0, 1.0, 1.0);
const OPAQUE_BLACK: GdkRgba = GdkRgba::new(0.0, 0.0, 0.0, 1.0);
const HALF_BLUE: GdkRgba = GdkRgba::new(0.0, 0.0, 1.0, 0.5);
const OPAQUE_GREEN: GdkRgba = GdkRgba::new(0.0, 1.0, 0.0, 1.0);
const OPAQUE_ALPHA: u16 = u16::MAX;
/// Half alpha rounds to 0x8000 in the alpha property; the deprecated getter truncates.
const HALF_ALPHA: u16 = 0x8000;
const HALF_ALPHA_TRUNCATED: u16 = 0x7fff;
const GDK_RED: GdkColor = GdkColor {
    pixel: 0,
    red: u16::MAX,
    green: 0,
    blue: 0,
};
const BUTTON_TITLE: &str = "Pick a Color";
const SELECTION_TITLE: &str = "Color Selection";
/// gdk_rgba_hash: red + (green << 11) + (blue << 22) + (alpha >> 6), channels scaled to 16 bits.
const RED_HASH_MAX_CHANNEL: u32 = u16::MAX as u32;
const GDK_ALPHA_HASH_SHIFT: u32 = 6;
const INDICATOR_SIDE: u32 = 8;
const HSV_SIZE: i32 = 60;
const HSV_RING_WIDTH: i32 = 8;

/// The interface defaults of GtkColorChooser over the widget implementation.
struct PlainChooser;

impl ColorChooserClass for PlainChooser {}

/// Counts indicator draws; it paints nothing.
struct CountingIndicator(Rc<Cell<u32>>);

impl CheckButtonClass for CountingIndicator {
    fn draw_indicator(
        &self,
        _button: &CheckButton,
        _context: &GdkRasterContext,
    ) -> Result<(), CheckIndicatorDrawError> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

fn chooser() -> ColorChooser {
    ColorChooser::with_settings(Rc::new(PlainChooser), &ColorChooserSettings::new_memory()).unwrap()
}

/// Records ColorChooserChange property names of choosers, buttons and selections.
fn change_log() -> (
    NameLog,
    impl Fn(&hex_toolkit::color_chooser::ColorChooserChange),
) {
    let log = NameLog::default();
    let sink = log.clone();
    (
        log,
        move |change: &hex_toolkit::color_chooser::ColorChooserChange| sink.push(change.property),
    )
}

fn toggle_log(toggle: &ToggleButton) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    toggle
        .connect_toggle_property_notify(move |event| sink.push(event.name))
        .unwrap();
    log
}

fn raster_context() -> GdkRasterContext {
    let dimensions = PixelDimensions::new(INDICATOR_SIDE, INDICATOR_SIDE).unwrap();
    let surface = GdkRasterSurface::allocate(
        dimensions,
        ScaleFactor::new(1, 1).unwrap(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap();
    GdkRasterContext::new(&surface).unwrap()
}

#[test]
fn toggle_button_constructors_and_defaults() {
    on_scenario_stack(|| {
        let empty = ToggleButton::new_empty();
        assert_eq!(empty.label(), "");
        let labelled = ToggleButton::new_with_label("Toggle");
        assert_eq!(labelled.label(), "Toggle");
        assert!(!labelled.button().use_underline());
        let mnemonic = ToggleButton::new_with_mnemonic("_Toggle");
        assert_eq!(mnemonic.label(), "_Toggle");
        assert!(mnemonic.button().use_underline());
        for toggle in [&empty, &labelled, &mnemonic] {
            assert!(!toggle.is_active());
            assert!(!toggle.get_inconsistent());
            assert!(!toggle.get_mode(), "a plain toggle draws no indicator");
            assert_eq!(toggle.toggle_property("active"), Some(false));
            assert_eq!(toggle.toggle_property("draw-indicator"), Some(false));
            assert_eq!(toggle.toggle_property("inconsistent"), Some(false));
        }
        assert_eq!(labelled.toggle_property("no-such-property"), None);

        OffscreenHost::cycle(&OwnedWidget::new(labelled.clone()));
        assert!(!labelled.is_active(), "getters stay safe after destroy");
        assert!(labelled.set_active(true).is_err());
    });
}

#[test]
fn toggle_button_round_trips_and_toggled() {
    on_scenario_stack(|| {
        let toggle = ToggleButton::new_with_label("Toggle");
        let log = toggle_log(&toggle);
        let toggled = Rc::new(Cell::new(0));
        let counter = toggled.clone();
        toggle
            .connect_toggled(move |_| counter.set(counter.get() + 1))
            .unwrap();
        for _ in 0..2 {
            toggle.set_active(true).unwrap();
            toggle.set_inconsistent(true).unwrap();
            toggle.set_mode(true).unwrap();
        }
        assert!(toggle.is_active() && toggle.get_inconsistent() && toggle.get_mode());
        // GTK 3.24 (gtk-k08 toggle probe): gtk_toggle_button_set_active notifies active from the
        // click and again itself, so one real change notifies it twice.
        assert_eq!(log.count("active"), 2);
        for name in ["inconsistent", "draw-indicator"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(toggled.get(), 1, "an equal active emits no toggled");

        toggle.toggled().unwrap();
        assert_eq!(toggled.get(), 2, "toggled() emits without a change");
        assert!(toggle.is_active());
        assert_eq!(log.count("active"), 2);

        toggle.set_toggle_property("active", false).unwrap();
        assert!(!toggle.is_active());
        assert_eq!(toggled.get(), 3);
        assert!(
            toggle
                .set_toggle_property("no-such-property", true)
                .is_err()
        );
    });
}

#[test]
fn check_button_constructors_and_indicator() {
    on_scenario_stack(|| {
        let empty = CheckButton::new_empty();
        assert_eq!(empty.label(), "");
        let labelled = CheckButton::new_with_label("Check");
        assert_eq!(labelled.label(), "Check");
        let mnemonic = CheckButton::new_with_mnemonic("_Check");
        assert!(mnemonic.button().use_underline());
        for check in [&empty, &labelled, &mnemonic] {
            assert!(!check.is_active());
            assert!(
                check.presentation().draw_indicator,
                "checks draw indicators"
            );
            assert!(!check.presentation().inconsistent);
        }

        let context = raster_context();
        assert!(!labelled.draw_indicator(&context).unwrap(), "no class slot");
        let draws = Rc::new(Cell::new(0));
        labelled.set_class(Some(Rc::new(CountingIndicator(draws.clone()))));
        assert!(labelled.draw_indicator(&context).unwrap());
        assert_eq!(draws.get(), 1);

        labelled.set_active(true).unwrap();
        assert!(labelled.snapshot().active);
        OffscreenHost::cycle(&OwnedWidget::new(labelled.clone()));
        assert!(labelled.is_active(), "getters stay safe after destroy");
        assert!(labelled.draw_indicator(&context).is_err());
    });
}

#[test]
fn gdk_rgba_parse_format_copy_hash() {
    let red = GdkRgba::parse("red").unwrap();
    assert_eq!(red, GdkRgba::new(1.0, 0.0, 0.0, 1.0));
    assert_eq!(GdkRgba::parse("#00ff00").unwrap(), OPAQUE_GREEN);
    assert_eq!(
        GdkRgba::parse("rgba(0,0,255,0.5)").unwrap(),
        HALF_BLUE,
        "rgba() keeps alpha"
    );
    assert!(GdkRgba::parse("").is_err());
    assert!(GdkRgba::parse("not-a-color").is_err());
    assert!(GdkRgba::parse("rgb(1,2)").is_err());

    assert_eq!(red.to_string().unwrap(), "rgb(255,0,0)");
    assert_eq!(HALF_BLUE.to_string().unwrap(), "rgba(0,0,255,0.5)");
    assert!(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0).to_string().is_err());

    let copy = red.copy();
    assert!(copy.equal(&red));
    assert!(!copy.equal(&OPAQUE_GREEN));
    GdkRgba::free(copy);
    assert_eq!(
        red.hash().unwrap(),
        RED_HASH_MAX_CHANNEL + (RED_HASH_MAX_CHANNEL >> GDK_ALPHA_HASH_SHIFT)
    );
    assert_eq!(
        red.hash().unwrap(),
        GdkRgba::parse("red").unwrap().hash().unwrap()
    );
    assert!(GdkRgba::new(-1.0, 0.0, 0.0, 1.0).hash().is_err());
}

#[test]
fn color_button_constructors_and_defaults() {
    on_scenario_stack(|| {
        let button = ColorButton::new().unwrap();
        assert_eq!(button.get_rgba(), OPAQUE_BLACK);
        assert_eq!(button.get_color(), GdkColor::default());
        assert_eq!(button.get_alpha(), OPAQUE_ALPHA);
        assert!(!button.get_use_alpha());
        assert_eq!(button.get_title().as_deref(), Some(BUTTON_TITLE));
        assert!(!button.show_editor());
        assert!(matches!(
            button.get_property("show-editor").unwrap(),
            ColorControlValue::Bool(false)
        ));
        assert!(button.get_property("no-such-property").is_err());

        let blue = ColorButton::new_with_rgba(HALF_BLUE).unwrap();
        assert_eq!(blue.get_rgba(), HALF_BLUE);
        assert_eq!(blue.get_alpha(), HALF_ALPHA_TRUNCATED);
        assert!(matches!(
            blue.get_property("alpha").unwrap(),
            ColorControlValue::Alpha(HALF_ALPHA)
        ));
        let red = ColorButton::new_with_color(GDK_RED).unwrap();
        assert_eq!(red.get_color(), GDK_RED);
        assert_eq!(red.get_alpha(), OPAQUE_ALPHA);
        assert!(ColorButton::new_with_rgba(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0)).is_err());

        OffscreenHost::cycle(&OwnedWidget::new(blue.clone()));
        assert_eq!(
            blue.get_rgba(),
            HALF_BLUE,
            "getters stay safe after destroy"
        );
    });
}

#[test]
fn color_button_round_trips_notify() {
    on_scenario_stack(|| {
        let button = ColorButton::new().unwrap();
        let (log, sink) = change_log();
        button.connect_changed(sink);
        button.set_rgba(HALF_BLUE).unwrap();
        assert_eq!(button.get_rgba(), HALF_BLUE);
        for name in ["rgba", "color", "alpha"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        log.clear();
        button.set_color(GDK_RED).unwrap();
        assert_eq!(button.get_color(), GDK_RED);
        assert_eq!(
            button.get_alpha(),
            HALF_ALPHA_TRUNCATED,
            "set_color keeps alpha"
        );
        assert_eq!(log.count("color"), 1);
        button.set_alpha(OPAQUE_ALPHA).unwrap();
        assert_eq!(button.get_alpha(), OPAQUE_ALPHA);
        assert_eq!(log.count("alpha"), 1);

        log.clear();
        button.set_use_alpha(true).unwrap();
        button.set_use_alpha(true).unwrap();
        assert!(button.get_use_alpha());
        assert_eq!(log.count("use-alpha"), 1);
        button.set_title(Some("Choose")).unwrap();
        assert_eq!(button.get_title().as_deref(), Some("Choose"));
        assert_eq!(log.count("title"), 1);
        assert!(button.set_title(Some("bad\0title")).is_err());
        button.set_show_editor(true).unwrap();
        assert!(button.show_editor());
        assert_eq!(log.count("show-editor"), 1);
        button
            .set_property("rgba", ColorControlValue::Rgba(OPAQUE_GREEN))
            .unwrap();
        assert!(matches!(
            button.get_property("rgba").unwrap(),
            ColorControlValue::Rgba(rgba) if rgba == OPAQUE_GREEN
        ));
        assert!(
            button
                .set_property("rgba", ColorControlValue::Bool(true))
                .is_err()
        );

        let sets = Rc::new(Cell::new(0));
        let counter = sets.clone();
        button.connect_color_set(move |_| counter.set(counter.get() + 1));
        button.accept_color(HALF_BLUE).unwrap();
        assert_eq!(button.get_rgba(), HALF_BLUE);
        assert_eq!(sets.get(), 1, "color-set follows an accepted dialog color");
    });
}

#[test]
fn color_chooser_widget_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let chooser = chooser();
        assert_eq!(chooser.get_rgba(), OPAQUE_WHITE, "no selection reads white");
        assert!(chooser.get_use_alpha());
        assert!(!chooser.editor_visible());
        assert!(matches!(
            chooser.get_property("show-editor").unwrap(),
            ColorControlValue::Bool(false)
        ));
        assert!(
            !chooser.palettes().is_empty(),
            "the default palette is present"
        );
        let shared = ColorChooser::new().unwrap();
        assert!(shared.get_use_alpha() && !shared.editor_visible());

        let (log, sink) = change_log();
        chooser.connect_changed(sink);
        chooser.set_rgba(HALF_BLUE).unwrap();
        assert_eq!(chooser.get_rgba(), HALF_BLUE);
        assert_eq!(log.count("rgba"), 1);
        chooser.set_use_alpha(false).unwrap();
        assert!(!chooser.get_use_alpha());
        assert_eq!(log.count("use-alpha"), 1);
        assert_eq!(
            chooser.get_rgba().alpha,
            1.0,
            "alpha reads opaque without use-alpha"
        );
        chooser
            .set_property("show-editor", ColorControlValue::Bool(true))
            .unwrap();
        assert!(chooser.editor_visible());
        assert_eq!(log.count("show-editor"), 1);
        assert!(
            chooser
                .set_rgba(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0))
                .is_err()
        );
        assert!(chooser.get_property("no-such-property").is_err());

        let activated = Rc::new(Cell::new(0));
        let counter = activated.clone();
        chooser.connect_color_activated(move |_| counter.set(counter.get() + 1));
        assert!(chooser.activate_color(OPAQUE_GREEN).is_err(), "hidden");
        chooser.set_editor_visible(false).unwrap();
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(chooser.clone());
        host.map(&owned);
        chooser.activate_color(OPAQUE_GREEN).unwrap();
        assert_eq!(activated.get(), 1);
        assert_eq!(chooser.get_rgba(), OPAQUE_GREEN);
        host.unmap_and_destroy(&owned);
        assert!(!chooser.get_use_alpha(), "getters stay safe after destroy");
    });
}

#[test]
fn color_chooser_add_palette() {
    on_scenario_stack(|| {
        let chooser = chooser();
        let colors = [OPAQUE_WHITE, OPAQUE_BLACK, OPAQUE_GREEN, HALF_BLUE];
        chooser
            .add_palette(BoxOrientation::Horizontal, 2, Some(&colors))
            .unwrap();
        let palettes = chooser.palettes();
        assert_eq!(palettes.len(), 1, "a custom palette replaces the default");
        assert_eq!(palettes[0].orientation, BoxOrientation::Horizontal);
        chooser.set_rgba(OPAQUE_GREEN).unwrap();
        assert_eq!(chooser.get_rgba(), OPAQUE_GREEN);
        chooser
            .add_palette(BoxOrientation::Vertical, 1, None)
            .unwrap();
        assert!(chooser.palettes().is_empty(), "None removes every palette");
        assert!(
            chooser
                .add_palette(BoxOrientation::Vertical, 0, Some(&colors))
                .is_err()
        );
    });
}

#[test]
fn color_chooser_dialog_show_editor_and_lifecycle() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let parent = fixture.window();
        let dialog = ColorChooserDialog::new(Some("Colors"), Some(&parent)).unwrap();
        assert!(!dialog.get_show_editor());
        assert!(dialog.get_use_alpha());
        let (log, sink) = change_log();
        dialog.connect_changed(sink);
        dialog.set_show_editor(true).unwrap();
        assert!(dialog.get_show_editor());
        assert_eq!(log.count("show-editor"), 1);
        dialog.set_show_editor(false).unwrap();
        dialog.set_rgba(OPAQUE_GREEN).unwrap();
        assert_eq!(dialog.get_rgba(), OPAQUE_GREEN);
        assert!(matches!(
            dialog.get_property("show-editor").unwrap(),
            ColorControlValue::Bool(false)
        ));
        assert!(
            ColorChooserDialog::new(None, None).is_ok(),
            "title and parent are optional"
        );

        let window = dialog.window().widget();
        bind_text_services(&window);
        fixture.cycle_toplevel(&window);
        assert!(!dialog.get_show_editor(), "getters stay safe after destroy");
    });
}

#[test]
fn color_selection_defaults_and_round_trips() {
    on_scenario_stack(|| {
        // gtk_color_selection_new: white with the opacity control (gtk-k11 colors.c probe).
        let selection = ColorSelection::new().unwrap();
        let white = GdkColor {
            pixel: 0,
            red: u16::MAX,
            green: u16::MAX,
            blue: u16::MAX,
        };
        assert_eq!(selection.get_current_rgba(), OPAQUE_WHITE);
        assert_eq!(selection.get_previous_rgba(), OPAQUE_WHITE);
        assert_eq!(selection.get_current_color(), white);
        assert_eq!(selection.get_previous_color(), white);
        assert_eq!(selection.get_current_alpha(), OPAQUE_ALPHA);
        assert_eq!(selection.get_previous_alpha(), OPAQUE_ALPHA);
        assert!(selection.get_has_opacity_control());
        assert!(!selection.get_has_palette());
        assert!(!selection.is_adjusting());

        let (log, sink) = change_log();
        selection.connect_property_changed(sink);
        selection.set_has_opacity_control(false).unwrap();
        let changed = Rc::new(Cell::new(0));
        let counter = changed.clone();
        selection.connect_color_changed(move |_| counter.set(counter.get() + 1));
        selection.set_current_rgba(HALF_BLUE).unwrap();
        assert_eq!(
            selection.get_current_alpha(),
            OPAQUE_ALPHA,
            "alpha reads opaque without the opacity control"
        );
        assert!(changed.get() >= 1, "color-changed follows a new color");
        // GTK's update_color notifies current-color and current-alpha, not current-rgba.
        for (name, count) in [
            ("current-rgba", 0),
            ("current-color", 1),
            ("current-alpha", 1),
        ] {
            assert_eq!(log.count(name), count, "{name}");
        }

        for _ in 0..2 {
            selection.set_has_opacity_control(true).unwrap();
            selection.set_has_palette(true).unwrap();
        }
        assert!(selection.get_has_opacity_control() && selection.get_has_palette());
        assert_eq!(
            log.count("has-opacity-control"),
            2,
            "off, then on; equal writes are silent"
        );
        assert_eq!(log.count("has-palette"), 1);
        assert_eq!(selection.get_current_rgba(), HALF_BLUE);
        assert_eq!(
            selection.get_previous_rgba(),
            HALF_BLUE,
            "the first color also becomes the previous one"
        );
        selection.set_current_color(GDK_RED).unwrap();
        assert_eq!(selection.get_current_color(), GDK_RED);
        assert_eq!(selection.get_current_alpha(), HALF_ALPHA, "alpha is kept");
        selection.set_current_alpha(OPAQUE_ALPHA).unwrap();
        assert_eq!(selection.get_current_alpha(), OPAQUE_ALPHA);
        selection.set_previous_rgba(OPAQUE_GREEN).unwrap();
        assert_eq!(selection.get_previous_rgba(), OPAQUE_GREEN);
        selection.set_previous_color(GDK_RED).unwrap();
        assert_eq!(selection.get_previous_color(), GDK_RED);
        selection.set_previous_alpha(HALF_ALPHA).unwrap();
        assert_eq!(selection.get_previous_alpha(), HALF_ALPHA);
        assert_eq!(
            selection.get_current_rgba().red,
            1.0,
            "previous leaves current"
        );
        assert!(
            selection
                .set_current_rgba(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0))
                .is_err()
        );
        assert!(matches!(
            selection.get_property("has-palette").unwrap(),
            ColorControlValue::Bool(true)
        ));

        OffscreenHost::cycle(&OwnedWidget::new(selection.clone()));
        assert!(
            selection.get_has_palette(),
            "getters stay safe after destroy"
        );
    });
}

#[test]
fn color_selection_palette_strings_and_hook() {
    let colors = ColorSelection::palette_from_string("#FF0000:#00FF00").unwrap();
    assert_eq!(colors.len(), 2);
    assert_eq!(colors[0], GDK_RED);
    assert_eq!(
        ColorSelection::palette_to_string(&colors),
        "#FF0000:#00FF00"
    );
    assert!(ColorSelection::palette_from_string("#FF0000:bogus").is_err());
    assert_eq!(ColorSelection::palette_to_string(&[]), "");

    let registry = SettingsRegistry::new();
    let hooks = ColorPaletteHooks::new(&registry);
    let hook: ColorPaletteWithScreenHook = Rc::new(|_, _| Ok(()));
    assert!(
        hooks
            .set_change_palette_with_screen_hook(Some(hook))
            .is_none()
    );
    let replaced = hooks.set_change_palette_with_screen_hook(None);
    assert!(replaced.is_some(), "replacing returns the installed hook");
    assert!(hooks.set_change_palette_with_screen_hook(None).is_none());
}

#[test]
fn color_selection_dialog_parts() {
    on_scenario_stack(|| {
        let dialog = ColorSelectionDialog::new(None).unwrap();
        assert_eq!(dialog.window().title().as_deref(), Some(SELECTION_TITLE));
        let selection = dialog.color_selection();
        assert!(!selection.get_has_palette());
        assert!(!selection.get_has_opacity_control());
        assert!(matches!(
            dialog.property(ColorSelectionDialogProperty::ColorSelection),
            ColorSelectionDialogValue::Selection(_)
        ));
        for property in [
            ColorSelectionDialogProperty::OkButton,
            ColorSelectionDialogProperty::CancelButton,
            ColorSelectionDialogProperty::HelpButton,
        ] {
            assert!(matches!(
                dialog.property(property),
                ColorSelectionDialogValue::Button(_)
            ));
        }
        let ColorSelectionDialogValue::Button(help) =
            dialog.property(ColorSelectionDialogProperty::HelpButton)
        else {
            unreachable!("help is a button");
        };
        assert!(!help.widget().is_visible(), "help starts hidden");
        let titled = ColorSelectionDialog::new(Some("Pick")).unwrap();
        assert_eq!(titled.window().title().as_deref(), Some("Pick"));
        dialog.window().widget().destroy();
        titled.window().widget().destroy();
        assert!(!selection.get_has_palette());
    });
}

#[test]
fn hsv_color_metrics_and_lifecycle() {
    on_scenario_stack(|| {
        let hsv = Hsv::new().unwrap();
        assert_eq!(
            hsv.get_metrics(),
            HsvMetrics {
                size: DEFAULT_HSV_SIZE,
                ring_width: DEFAULT_HSV_RING_WIDTH,
            }
        );
        let black = HsvColor {
            hue: 0.0,
            saturation: 0.0,
            value: 0.0,
        };
        assert_eq!(hsv.get_color(), black);
        assert!(!hsv.is_adjusting());

        let changed = Rc::new(Cell::new(0));
        let counter = changed.clone();
        hsv.connect_changed(move |_| counter.set(counter.get() + 1));
        let red = HsvColor {
            hue: 0.0,
            saturation: 1.0,
            value: 1.0,
        };
        hsv.set_color(red).unwrap();
        assert_eq!(hsv.get_color(), red);
        assert_eq!(changed.get(), 1);
        let invalid = HsvColor {
            hue: 0.0,
            saturation: 2.0,
            value: 1.0,
        };
        assert!(hsv.set_color(invalid).is_err());
        assert_eq!(hsv.get_color(), red);

        let metrics = HsvMetrics {
            size: HSV_SIZE,
            ring_width: HSV_RING_WIDTH,
        };
        hsv.set_metrics(metrics).unwrap();
        assert_eq!(hsv.get_metrics(), metrics);
        let too_wide = HsvMetrics {
            size: HSV_RING_WIDTH,
            ring_width: HSV_RING_WIDTH,
        };
        assert!(hsv.set_metrics(too_wide).is_err());
        assert_eq!(hsv.get_metrics(), metrics);

        assert_eq!(hsv_to_rgb(red).unwrap(), [1.0, 0.0, 0.0]);
        assert!(hsv_to_rgb(invalid).is_err());

        OffscreenHost::cycle(&OwnedWidget::new(hsv.clone()));
        assert_eq!(hsv.get_color(), red, "getters stay safe after destroy");
        assert!(!hsv.is_adjusting());
    });
}

#[test]
fn color_chooser_editor_maps_offscreen() {
    on_scenario_stack(|| {
        let chooser = chooser();
        chooser.set_editor_visible(true).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(chooser.clone()));
        assert!(chooser.take_source_error().is_none());
    });
}

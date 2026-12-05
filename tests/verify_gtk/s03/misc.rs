//! Module: hex_toolkit.tests.verify_gtk.s03.misc
//! Purpose: Check against GTK 3.24 the small leftovers of the style batch: settings parsers with
//! odd names and per display; error domains of real errors; widget paths with many, foreign and
//! repeated types; render_insertion_cursor (gtk2-r06 rows); gtk_cairo_should_draw_window and
//! gtk_cairo_transform_to_window between toplevels, an event box window and widget phases.
//! Created: 2026-12-01
//! Architecture: probes/misc3.out (V/probes/gtk3-s03/misc3.c) and the gtk2-r06 probe
//! r06/probes/misc.out (render_insertion_cursor rows). Caret pixel counts depend on each
//! renderer's line metrics (k07 glyph lesson): those rows compare painted or not.

use crate::gtk_r06_support::{K07R_CLASS, K07R_CSS, paint_report, painted};
use crate::gtk_s03_support::{Closer, KEY_FIELDS, Rows};
use crate::sweep::{ProbeTable, SETTLE_DEADLINE, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{CssProvider, CssProviderError};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_cairo::{
    GdkRasterContent, GdkRasterContext, GdkRasterSurface, cairo_should_draw_window,
    cairo_transform_to_window,
};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_keymap::GdkKeymap;
use hex_toolkit::gdk_window::{GdkWindow, GdkWindowRegion};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::icon_theme::{IconLookupFlags, IconTheme, IconThemeError};
use hex_toolkit::legacy_style::{StyleLayout, StyleLayoutCursor, render_insertion_cursor};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::settings::{
    STYLE_PROVIDER_PRIORITY_USER, SettingDomain, SettingParser, SettingSpec, SettingValue,
    SettingsError, SettingsRegistry,
};
use hex_toolkit::style_values::RcFlagsValue;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::{WidgetPath, WidgetPathTypes};
use hex_toolkit::{
    ToolkitDomainError, builder_error_quark, css_provider_error_quark, file_chooser_error_quark,
    icon_theme_error_quark, print_error_quark, recent_chooser_error_quark,
    recent_manager_error_quark,
};
use std::future::Future;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/misc3.out");
const R06_TABLE: &str = include_str!("../r06/probes/misc.out");
const CURSOR_CSS: &str = "label.k07r { caret-color: #ff0000; -gtk-secondary-caret-color: #0000ff; \
    font: 13px \"DejaVu Sans\"; }\n";
const PATH_ELEMENTS: usize = 1000;
const RASTER_SIDE: u32 = 24;
const PUMP_STEP: Duration = Duration::from_millis(2);
/// GTK answers should_draw for a destroyed GdkWindow from its stale native pointer; HexTk's
/// destroyed windows refuse every raster query (terminal destroy).
const DESTROYED_WINDOW: &str = "cairo_should_draw_window|image destroyed window";

fn integer(value: Result<SettingValue, SettingsError>) -> String {
    match value {
        Ok(SettingValue::Integer(value)) => value.to_string(),
        Ok(SettingValue::Unsigned(value)) => format!("0x{value:x}"),
        Ok(other) => format!("{other:?}"),
        Err(_) => "absent".to_owned(),
    }
}

fn spec(name: &str, default: i64) -> SettingSpec {
    SettingSpec {
        name: name.to_owned(),
        domain: SettingDomain::Integer {
            minimum: 0,
            maximum: 100,
        },
        default: SettingValue::Integer(default),
        read_only: false,
        ignored: false,
    }
}

fn screen(name: &str) -> (GdkDisplay, GdkScreen) {
    let display = GdkDisplay::new(name).unwrap();
    let screen = GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap();
    (display, screen)
}

#[test]
fn settings_parsers_refuse_duplicates_and_missing_parsers_per_display_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("settings install_property_parser and get_for_screen");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let registry = SettingsRegistry::new();
    let (_first, default_screen) = screen(":gtk3-s03-settings");
    let settings = registry.get_for_screen(&default_screen).unwrap();
    let parser: Rc<SettingParser> = Rc::new(|text: &str| {
        text.trim()
            .parse::<i64>()
            .map(SettingValue::Integer)
            .map_err(|_| SettingsError::InvalidValue)
    });
    registry
        .install_property_parser(spec("k07-dup", 5), Some(parser.clone()))
        .unwrap();
    let refused = registry
        .install_property_parser(spec("k07-dup", 9), Some(parser.clone()))
        .is_err();
    rows.sweep.check("duplicate", "refused", refused, true);
    rows.check(
        "settings_install_property_parser",
        "duplicate",
        integer(settings.get("k07-dup")),
    );
    let refused = registry
        .install_property_parser(spec("gtk-double-click-time", 9), Some(parser.clone()))
        .is_err();
    rows.sweep.check("built-in name", "refused", refused, true);
    rows.check(
        "settings_install_property_parser",
        "built-in name",
        integer(settings.get("gtk-double-click-time")),
    );
    registry
        .install_property_parser(spec("k07_under", 6), Some(parser.clone()))
        .unwrap();
    rows.check(
        "settings_install_property_parser",
        "underscore",
        integer(settings.get("k07-under")),
    );
    let refused = registry
        .install_property_parser(spec("k07-null", 6), None)
        .is_err();
    rows.sweep.check("null parser", "refused", refused, true);
    rows.check(
        "settings_install_property_parser",
        "null parser",
        integer(settings.get("k07-null")),
    );
    let flags = SettingSpec {
        name: "k07-flags2".to_owned(),
        domain: SettingDomain::Flags(
            [
                (1, "GTK_EXPAND", "expand"),
                (2, "GTK_SHRINK", "shrink"),
                (4, "GTK_FILL", "fill"),
            ]
            .into_iter()
            .map(|(value, name, nickname)| RcFlagsValue {
                value,
                name: name.to_owned(),
                nickname: nickname.to_owned(),
            })
            .collect(),
        ),
        default: SettingValue::Integer(4),
        read_only: false,
        ignored: false,
    };
    let flags_parser: Rc<SettingParser> = Rc::new(|text: &str| {
        text.trim()
            .parse::<i64>()
            .map(SettingValue::Integer)
            .map_err(|_| SettingsError::InvalidValue)
    });
    registry
        .install_property_parser(flags, Some(flags_parser))
        .unwrap();
    rows.check(
        "settings_install_property_parser",
        "flags with parser",
        match settings.get("k07-flags2") {
            Ok(SettingValue::Integer(value)) => format!("0x{value:x}"),
            other => integer(other),
        },
    );
    let again = registry.get_for_screen(&default_screen).unwrap();
    rows.check(
        "settings_get_for_screen",
        "default twice",
        if again.shares_settings_with(&settings) {
            "same"
        } else {
            "other"
        },
    );
    let (_second, second_screen) = screen(":gtk3-s03-settings-2");
    let (_third, third_screen) = screen(":gtk3-s03-settings-3");
    let second = registry.get_for_screen(&second_screen).unwrap();
    let third = registry.get_for_screen(&third_screen).unwrap();
    let same = |left: &hex_toolkit::settings::Settings, right: &hex_toolkit::settings::Settings| {
        if left.shares_settings_with(right) {
            "same"
        } else {
            "other"
        }
    };
    let second_again = registry.get_for_screen(&second_screen).unwrap();
    rows.check(
        "settings_get_for_screen",
        "two more displays",
        format!(
            "{} {} again {}",
            same(&second, &settings),
            same(&third, &second),
            same(&second_again, &second)
        ),
    );
    rows.check(
        "settings_get_for_screen",
        "installed on another display",
        integer(second.get("k07-dup")),
    );
    sweep.finish();
}

#[test]
fn error_domains_classify_real_errors_and_stay_distinct_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("error domains");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let provider = CssProvider::new();
    let domain = match provider
        .load_from_data("label { color: nonsense; }", STYLE_PROVIDER_PRIORITY_USER)
    {
        Err(CssProviderError::Css(error)) if error.domain() == css_provider_error_quark() => "css",
        _ => "other",
    };
    rows.check("css_provider_error_quark", "parse error domain", domain);
    let theme = IconTheme::new();
    theme
        .set_search_path(&[std::path::PathBuf::from("/k07/none")])
        .unwrap();
    let missing = match theme.load_icon("s03-missing", 16, IconLookupFlags::default()) {
        Err(error @ IconThemeError::MissingIcon) if error.domain() == icon_theme_error_quark() => {
            "icon-theme code=0".to_owned()
        }
        other => format!("other {:?}", other.err()),
    };
    rows.check("icon_theme_error_quark", "missing icon domain", missing);
    let others = [
        builder_error_quark(),
        file_chooser_error_quark(),
        print_error_quark(),
        recent_chooser_error_quark(),
        recent_manager_error_quark(),
    ];
    let clash = others
        .iter()
        .filter(|domain| {
            **domain == css_provider_error_quark() || **domain == icon_theme_error_quark()
        })
        .count();
    rows.check(
        "css_provider_error_quark",
        "distinct from other domains",
        clash.to_string(),
    );
    rows.check(
        "icon_theme_error_quark",
        "distinct from other domains",
        clash.to_string(),
    );
    sweep.finish();
}

#[test]
fn widget_paths_append_many_foreign_and_repeated_types_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("widget path append_type");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let window = types.register("GtkWindow", Some(&widget)).unwrap();
    let boxed = types.register("GtkBox", Some(&widget)).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();
    let object = types.register("GObject", None).unwrap();
    let path = WidgetPath::new();
    let mut last = usize::MAX;
    for index in 0..PATH_ELEMENTS {
        last = path
            .append_type(if index % 2 == 1 { &boxed } else { &window })
            .unwrap();
    }
    rows.check(
        "append_type",
        "1000 elements",
        format!("{last} length={}", path.length()),
    );
    let small = WidgetPath::new();
    small.append_type(&label).unwrap();
    let copy = small.copy();
    let index = copy.append_type(&object).unwrap();
    rows.check(
        "append_type",
        "non-widget type",
        format!(
            "{index} leaf={} original={} is_label={}",
            copy.get_object_type()
                .map_or("null".to_owned(), |leaf| leaf.name().to_owned()),
            small.length(),
            i32::from(copy.is_type(&label))
        ),
    );
    let index = copy.append_type(&label).unwrap();
    rows.check(
        "append_type",
        "same type twice",
        format!("{index} length={}", copy.length()),
    );
    sweep.finish();
}

/// Polls a future while the runtime context iterates until it completes; a deadline miss fails.
fn run<T>(scene: &Scene, future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let context = scene.runtime().context();
    let mut task = Context::from_waker(Waker::noop());
    let start = Instant::now();
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut task) {
            return value;
        }
        assert!(
            start.elapsed() < SETTLE_DEADLINE,
            "the native future completes"
        );
        let _ = context.iteration();
        std::thread::sleep(PUMP_STEP);
    }
}

#[test]
fn render_insertion_cursor_places_carets_like_gtk() {
    let table = ProbeTable::parse(R06_TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let subject = crate::gtk_r06_support::Subject::new(&scene, crate::sweep::Phase::Mapped);
    let provider = CssProvider::new();
    provider
        .load_from_data(CURSOR_CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    subject
        .context
        .add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    assert!(subject.context.has_class(K07R_CLASS) && !K07R_CSS.is_empty());
    let native = subject.placed.window().unwrap().get_screen().unwrap();
    let settings = native.get_settings().unwrap();
    let keymap = run(
        &scene,
        GdkKeymap::get_default(&scene.runtime().display_manager()),
    )
    .unwrap();
    let layout = subject
        .label
        .widget()
        .create_pango_layout(Some("k07"))
        .unwrap();
    let mut sweep = Sweep::new("render_insertion_cursor");
    let mut cursor = |step: &str, x: f64, y: f64, index: usize, direction| {
        let request = StyleLayoutCursor {
            layout: StyleLayout {
                layout: layout.clone(),
                x,
                y,
            },
            index,
            direction,
            clip: None,
        };
        let paint = run(
            &scene,
            render_insertion_cursor(
                &subject.context,
                &settings,
                &keymap,
                &request,
                FlattenOptions::default(),
            ),
        );
        let key = format!("render_insertion_cursor|{step}");
        // The gtk2-r06 rows print the painted pixel count alone ("count=17").
        let want = table.want(&key) != "count=0";
        sweep.check(&key, "painted", painted(&paint_report(&paint)), want);
    };
    let ltr = WidgetLayoutDirection::LeftToRight;
    cursor("index 1", 2.0, 2.0, 1, ltr);
    cursor("index 0", 2.0, 2.0, 0, ltr);
    cursor("end rtl", 2.0, 2.0, 3, WidgetLayoutDirection::RightToLeft);
    cursor("outside", -40.0, -40.0, 1, ltr);
    subject.label.widget().destroy();
    cursor("destroyed", 2.0, 2.0, 1, ltr);
    sweep.finish();
}

fn image_context() -> GdkRasterContext {
    let surface = GdkRasterSurface::allocate(
        PixelDimensions::new(RASTER_SIDE, RASTER_SIDE).unwrap(),
        ScaleFactor::new(1, 1).unwrap(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap();
    GdkRasterContext::new(&surface).unwrap()
}

/// misc3.c's scene: toplevel A holding an event box (margins 3,4) holding a label (margins
/// 7,5, start-aligned), and an empty toplevel B, both mapped.
struct CairoScene {
    a: hex_toolkit::window::Window,
    b: hex_toolkit::window::Window,
    event_box: EventBox,
    label: Label,
    _owned: Vec<OwnedWidget>,
}

impl CairoScene {
    fn new(scene: &Scene) -> Self {
        let a = scene.window();
        let b = scene.window();
        let event_box = EventBox::new();
        let label = Label::new("k07");
        let label_widget = label.widget();
        label_widget.set_margin_start(7).unwrap();
        label_widget.set_margin_top(5).unwrap();
        label_widget
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start)
            .unwrap();
        label_widget
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start)
            .unwrap();
        let box_widget = event_box.widget();
        box_widget.set_margin_start(3).unwrap();
        box_widget.set_margin_top(4).unwrap();
        let owned_label = OwnedWidget::new(label.clone());
        let owned_box = OwnedWidget::new(event_box.clone());
        event_box.add(&owned_label).unwrap();
        a.set_child(Some(&owned_box)).unwrap();
        label_widget.show().unwrap();
        box_widget.show().unwrap();
        a.widget().show().unwrap();
        b.widget().show().unwrap();
        assert!(scene.settle_until(|| label_widget.get_mapped() && b.widget().get_mapped()));
        scene.settle_for(Duration::from_millis(50));
        Self {
            a,
            b,
            event_box,
            label,
            _owned: vec![owned_label, owned_box],
        }
    }

    fn windows(&self) -> (GdkWindow, GdkWindow, GdkWindow) {
        (
            self.a.widget().get_window().unwrap(),
            self.b.widget().get_window().unwrap(),
            self.event_box.widget().get_window().unwrap(),
        )
    }
}

impl Drop for CairoScene {
    fn drop(&mut self) {
        self.a.widget().destroy();
        self.b.widget().destroy();
    }
}

fn flag(result: Result<bool, hex_toolkit::gdk_cairo::GdkRasterError>) -> String {
    result.map_or("error".to_owned(), |value| value.to_string())
}

#[test]
fn cairo_should_draw_window_follows_frames_and_native_ancestors_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let cairo = CairoScene::new(&scene);
    let (aw, bw, _) = cairo.windows();
    let mut sweep = Sweep::new("gtk_cairo_should_draw_window");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let image = image_context();
    rows.check(
        "cairo_should_draw_window",
        "image own",
        flag(cairo_should_draw_window(&image, &aw)),
    );
    rows.check(
        "cairo_should_draw_window",
        "image other toplevel",
        flag(cairo_should_draw_window(&image, &bw)),
    );
    let region = GdkWindowRegion::new([PixelRect::new(0, 0, 10, 10).unwrap()]);
    let frame = run(&scene, aw.begin_draw_frame(&region)).unwrap();
    let context = frame.get_cairo_context().unwrap();
    for (step, window) in [("frame own", &aw), ("frame other toplevel", &bw)] {
        rows.check(
            "cairo_should_draw_window",
            step,
            flag(cairo_should_draw_window(&context, window)),
        );
    }
    run(&scene, aw.end_draw_frame(frame)).unwrap();
    let frame = run(&scene, bw.begin_draw_frame(&region)).unwrap();
    let context = frame.get_cairo_context().unwrap();
    rows.check(
        "cairo_should_draw_window",
        "other frame",
        flag(cairo_should_draw_window(&context, &aw)),
    );
    run(&scene, bw.end_draw_frame(frame)).unwrap();
    drop(cairo);
    assert_eq!(table.want(DESTROYED_WINDOW), "true", "{DESTROYED_WINDOW}");
    rows.sweep.check(
        DESTROYED_WINDOW,
        "refused",
        flag(cairo_should_draw_window(&image, &aw)),
        "error".to_owned(),
    );
    sweep.finish();
}

#[test]
fn cairo_should_draw_window_accepts_child_windows_of_the_frame_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let cairo = CairoScene::new(&scene);
    let (aw, _, ew) = cairo.windows();
    let mut sweep = Sweep::new("gtk_cairo_should_draw_window child windows");
    let region = GdkWindowRegion::new([PixelRect::new(0, 0, 10, 10).unwrap()]);
    let frame = run(&scene, aw.begin_draw_frame(&region)).unwrap();
    let context = frame.get_cairo_context().unwrap();
    sweep.check(
        "cairo_should_draw_window|frame child window",
        "probe",
        flag(cairo_should_draw_window(&context, &ew)),
        table
            .want("cairo_should_draw_window|frame child window")
            .to_owned(),
    );
    run(&scene, aw.end_draw_frame(frame)).unwrap();
    sweep.finish();
}

fn translated(scene: &Scene, widget: &WidgetState, window: &GdkWindow) -> String {
    let context = image_context();
    let _ = run(scene, cairo_transform_to_window(&context, widget, window));
    let [_, _, _, _, dx, dy] = context.transform().unwrap().coefficients();
    format!("{},{}", dx + 0.0, dy + 0.0)
}

#[test]
fn cairo_transform_to_window_translates_between_windows_and_phases_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let cairo = CairoScene::new(&scene);
    let (aw, bw, ew) = cairo.windows();
    let mut sweep = Sweep::new("gtk_cairo_transform_to_window");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let label: WidgetState = cairo.label.widget().clone();
    let event_box: WidgetState = cairo.event_box.widget().clone();
    let toplevel: WidgetState = cairo.a.widget().clone();
    for (step, widget, window) in [
        ("label in event box window", &label, &ew),
        ("label in toplevel window", &label, &aw),
        ("event box own window", &event_box, &ew),
        ("event box toplevel window", &event_box, &aw),
        ("toplevel child window", &toplevel, &ew),
        ("label other toplevel", &label, &bw),
    ] {
        rows.check(
            "cairo_transform_to_window",
            step,
            translated(&scene, widget, window),
        );
    }
    label.hide().unwrap();
    rows.check(
        "cairo_transform_to_window",
        "hidden label",
        translated(&scene, &label, &ew),
    );
    let loose = Label::new("k07");
    let _owned = OwnedWidget::new(loose.clone());
    crate::fixture::bind_text_services(&loose.widget());
    rows.check(
        "cairo_transform_to_window",
        "unrealized label",
        translated(&scene, &loose.widget(), &aw),
    );
    label.destroy();
    rows.check(
        "cairo_transform_to_window",
        "destroyed label",
        translated(&scene, &label, &ew),
    );
    sweep.finish();
}

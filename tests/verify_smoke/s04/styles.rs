//! Module: hex_toolkit.tests.verify_smoke.s04.styles
//! Purpose: Smoke the deprecated style classes Style, RcStyle, StyleProvider and ThemingEngine.
//! Created: 2026-11-16
//! Architecture: Context-less styles check gtk_style_init defaults; drawing and rendering use a
//! mapped label's style context and CellRenderContext in the shared offscreen host. Providers
//! and engines run on standalone style contexts with explicit widget path types.

use crate::fixture::{OffscreenHost, on_scenario_stack};
use hex_toolkit::cell_renderer::{CellPaint, CellRenderContext};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::legacy_style::{
    LegacyStyle, RcStyle, RcStyleData, RcStyleProperty, StyleFrameGap, StylePaintError,
    StyleProvider, StyleRenderRequest, StyleSide, ThemingEngine, ThemingEngineClass,
    ThemingEngines,
};
use hex_toolkit::style_context::{LegacyStyleState, StyleContext};
use hex_toolkit::style_values::{
    RcScanner, StyleProperties, StylePropertyRegistry, StylePropertySpec, StyleValue,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::{WidgetPath, WidgetPathState, WidgetPathTypes};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const WHITE: [u16; 3] = [u16::MAX; 3];
const BLACK: [u16; 3] = [0; 3];
const NORMAL_BG: [u16; 3] = [0xdcdc, 0xdada, 0xd5d5];
const SELECTED_BG: [u16; 3] = [0x4b4b, 0x6969, 0x8383];
const INSENSITIVE_FG: [u16; 3] = [0x7530; 3];
const ACTIVE_BASE: [u16; 3] = [0x9494, 0xa1a1, 0xadad];
const LEGACY_THICKNESS: [i32; 2] = [2, 2];
const DRAW_BOUNDS: (i64, i64, u32, u32) = (0, 0, 24, 24);
const BORDER_WIDTH: f64 = 3.0;
const CUSTOM_COLOR: [u16; 3] = [0x1111, 0x2222, 0x3333];
const ICON_SIDE: u32 = 8;
const ICON_COLOR: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};

/// A theming engine that keeps every default render handler.
struct SmokeEngine;

impl ThemingEngineClass for SmokeEngine {}

type Painter = fn(&LegacyStyle, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;

type EnginePainter = fn(&ThemingEngine, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn request_for(widget: &OwnedWidget) -> StyleRenderRequest {
    let context = CellRenderContext::for_widget(&widget.widget_state()).expect("cell context");
    let (x, y, width, height) = DRAW_BOUNDS;
    StyleRenderRequest::new(context, PixelRect::new(x, y, width, height).unwrap())
}

#[test]
fn style_defaults_palette_copy_and_signals() {
    let style = LegacyStyle::new();
    assert!(!style.has_context() && style.get_context().is_none());
    let bevel = style.get_bevel_colors(LegacyStyleState::Normal).unwrap();
    assert_eq!(bevel.background, NORMAL_BG);
    assert_eq!(bevel.black, BLACK);
    assert_eq!(
        style
            .get_bevel_colors(LegacyStyleState::Selected)
            .unwrap()
            .background,
        SELECTED_BG
    );
    assert_eq!(
        style
            .get_foreground_color(LegacyStyleState::Normal)
            .unwrap(),
        BLACK
    );
    assert_eq!(
        style
            .get_foreground_color(LegacyStyleState::Selected)
            .unwrap(),
        WHITE
    );
    assert_eq!(
        style
            .get_foreground_color(LegacyStyleState::Insensitive)
            .unwrap(),
        INSENSITIVE_FG
    );
    assert_eq!(
        style.get_base_color(LegacyStyleState::Normal).unwrap(),
        WHITE
    );
    assert_eq!(
        style.get_base_color(LegacyStyleState::Active).unwrap(),
        ACTIVE_BASE
    );
    assert_eq!(
        style.get_text_color(LegacyStyleState::Active).unwrap(),
        WHITE
    );
    assert_eq!(style.get_white_color().unwrap(), WHITE);
    assert_eq!(style.get_thickness().unwrap(), LEGACY_THICKNESS);
    let font = style.get_font().unwrap().expect("Sans 10");
    assert_eq!(font.family.as_deref(), Some("Sans"));
    assert!(
        style
            .get_foreground_color(LegacyStyleState::Focused)
            .is_err(),
        "only the five GtkStateType palette slots exist"
    );

    let copy = style.copy().unwrap();
    assert!(!copy.shares_style_with(&style));
    copy.set_foreground_color(LegacyStyleState::Normal, CUSTOM_COLOR)
        .unwrap();
    assert_eq!(
        copy.get_foreground_color(LegacyStyleState::Normal).unwrap(),
        CUSTOM_COLOR
    );
    assert_eq!(
        style
            .get_foreground_color(LegacyStyleState::Normal)
            .unwrap(),
        BLACK
    );
    copy.copy_into(&style).unwrap();
    assert_eq!(
        style
            .get_foreground_color(LegacyStyleState::Normal)
            .unwrap(),
        CUSTOM_COLOR
    );

    assert!(matches!(
        style.get_style_property("border-width", WidgetPathState::NORMAL),
        Ok(StyleValue::Number(width)) if width == 0.0
    ));
    assert!(
        style
            .get_style_property("no-such-property", WidgetPathState::NORMAL)
            .is_err()
    );
    let values = style
        .get(WidgetPathState::NORMAL, &["color", "border-width"])
        .unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(
        style
            .get_valist(WidgetPathState::NORMAL, &["border-width"])
            .unwrap()
            .len(),
        1
    );
    assert!(style.lookup_color("smoke-missing").unwrap().is_none());
    assert!(
        style.lookup_icon_set("gtk-ok").unwrap().is_none(),
        "no context, no icon sets"
    );

    let realized = Rc::new(Cell::new(0));
    let counter = realized.clone();
    style.connect_realize(move |_| counter.set(counter.get() + 1));
    let unrealized = Rc::new(Cell::new(0));
    let counter = unrealized.clone();
    let handler = style.connect_unrealize(move |_| counter.set(counter.get() + 1));
    style.realize();
    style.unrealize();
    assert_eq!((realized.get(), unrealized.get()), (1, 1));
    assert!(style.disconnect_unrealize(handler));
    style.unrealize();
    assert_eq!(unrealized.get(), 1);
    style.detach();
    style.init_from_rc(&RcStyle::new());

    let context = StyleContext::new_standalone().unwrap();
    let contextual = LegacyStyle::with_context(&context);
    assert!(contextual.has_context());
    assert!(
        contextual
            .get_context()
            .is_some_and(|current| current.id() == context.id())
    );
    assert!(
        contextual
            .lookup_icon_set("smoke-missing")
            .unwrap()
            .is_none()
    );
}

#[test]
fn style_and_theming_engine_draw_on_a_widget_context() {
    on_scenario_stack(|| {
        let label = shown_label("draw");
        let host = OffscreenHost::new();
        host.map(&label);
        let context = label.widget_state().get_style_context().unwrap();
        let style = LegacyStyle::with_context(&context);
        let mut request = request_for(&label);
        assert!(
            matches!(
                style.draw_extension(&request),
                Err(StylePaintError::Unsupported(_))
            ),
            "an extension needs its gap side"
        );
        request.gap = Some(StyleFrameGap {
            side: StyleSide::Bottom,
            start: 0.0,
            end: f64::from(DRAW_BOUNDS.2) / 2.0,
        });
        let painters: [(&str, Painter); 20] = [
            ("draw_arrow", LegacyStyle::draw_arrow),
            ("draw_box", LegacyStyle::draw_box),
            ("draw_box_gap", LegacyStyle::draw_box_gap),
            ("draw_check", LegacyStyle::draw_check),
            ("draw_diamond", LegacyStyle::draw_diamond),
            ("draw_expander", LegacyStyle::draw_expander),
            ("draw_extension", LegacyStyle::draw_extension),
            ("draw_flat_box", LegacyStyle::draw_flat_box),
            ("draw_focus", LegacyStyle::draw_focus),
            ("draw_handle", LegacyStyle::draw_handle),
            ("draw_hline", LegacyStyle::draw_hline),
            ("draw_layout", LegacyStyle::draw_layout),
            ("draw_option", LegacyStyle::draw_option),
            ("draw_resize_grip", LegacyStyle::draw_resize_grip),
            ("draw_shadow", LegacyStyle::draw_shadow),
            ("draw_shadow_gap", LegacyStyle::draw_shadow_gap),
            ("draw_slider", LegacyStyle::draw_slider),
            ("draw_spinner", LegacyStyle::draw_spinner),
            ("draw_tab", LegacyStyle::draw_tab),
            ("draw_vline", LegacyStyle::draw_vline),
        ];
        for (name, painter) in painters {
            assert!(painter(&style, &request).is_ok(), "{name}");
        }
        for (name, painter) in [
            ("draw_arrow", LegacyStyle::draw_arrow as Painter),
            ("draw_hline", LegacyStyle::draw_hline),
            ("draw_vline", LegacyStyle::draw_vline),
            ("draw_spinner", LegacyStyle::draw_spinner),
        ] {
            let paint = painter(&style, &request).unwrap();
            assert!(
                !paint.clipped_fills.is_empty(),
                "{name} draws with the theme colors"
            );
        }

        let engine = ThemingEngine::new(Some("smoke"), &context, Rc::new(SmokeEngine)).unwrap();
        assert!(
            matches!(
                engine.render_icon(&request),
                Err(StylePaintError::Unsupported(_))
            ),
            "an icon render needs pixels"
        );
        request.image = Some(icon_pixels());
        let renderers: [(&str, EnginePainter); 16] = [
            ("render_activity", ThemingEngine::render_activity),
            ("render_arrow", ThemingEngine::render_arrow),
            ("render_background", ThemingEngine::render_background),
            ("render_check", ThemingEngine::render_check),
            ("render_expander", ThemingEngine::render_expander),
            ("render_extension", ThemingEngine::render_extension),
            ("render_focus", ThemingEngine::render_focus),
            ("render_frame", ThemingEngine::render_frame),
            ("render_frame_gap", ThemingEngine::render_frame_gap),
            ("render_handle", ThemingEngine::render_handle),
            ("render_icon", ThemingEngine::render_icon),
            ("render_icon_surface", ThemingEngine::render_icon_surface),
            ("render_layout", ThemingEngine::render_layout),
            ("render_line", ThemingEngine::render_line),
            ("render_option", ThemingEngine::render_option),
            ("render_slider", ThemingEngine::render_slider),
        ];
        for (name, renderer) in renderers {
            assert!(renderer(&engine, &request).is_ok(), "{name}");
        }
        let icon = engine.render_icon(&request).unwrap();
        assert!(!icon.clipped_fills.is_empty(), "the icon is painted");
        host.unmap_and_destroy(&label);
    });
}

fn icon_pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, ICON_COLOR).unwrap(),
        RgbProfile::Srgb,
    ))
}

#[test]
fn rc_style_data_copy_merge_and_parse() {
    let style = RcStyle::new();
    let data = style.data();
    assert!(data.name.is_none());
    assert_eq!((data.x_thickness, data.y_thickness), (-1, -1));
    assert!(data.font.is_none() && data.properties.is_empty());
    assert!(data.colors.iter().flatten().all(Option::is_none));

    let mut custom = RcStyleData {
        name: Some("smoke".to_owned()),
        x_thickness: 4,
        ..RcStyleData::default()
    };
    custom.background_pixmaps[0] = Some("<parent>".to_owned());
    custom.properties.insert(
        ("GtkWidget".to_owned(), "focus-padding".to_owned()),
        RcStyleProperty {
            value: StyleValue::Number(2.0),
            origin: None,
        },
    );
    style.set_data(custom).unwrap();
    let mut invalid = RcStyleData::default();
    invalid.properties.insert(
        (String::new(), "x".to_owned()),
        RcStyleProperty {
            value: StyleValue::Number(1.0),
            origin: None,
        },
    );
    assert!(
        style.set_data(invalid).is_err(),
        "an empty owner type is rejected"
    );
    assert_eq!(
        style.data().name.as_deref(),
        Some("smoke"),
        "a refused set changes nothing"
    );

    let copy = style.copy().unwrap();
    assert_eq!(copy.data().x_thickness, 4);
    assert_eq!(copy.data().properties.len(), 1);
    assert!(copy.data().name.is_none(), "merge does not copy the name");
    let fresh = style.create_rc_style().unwrap();
    assert_eq!(fresh.data().x_thickness, -1);
    let target = RcStyle::new();
    let mut own = RcStyleData {
        x_thickness: 1,
        ..RcStyleData::default()
    };
    own.background_pixmaps[0] = Some("own".to_owned());
    target.set_data(own).unwrap();
    target.merge(&style).unwrap();
    assert_eq!(target.data().x_thickness, 1, "merge keeps set values");
    assert_eq!(target.data().background_pixmaps[0].as_deref(), Some("own"));
    assert_eq!(
        target.data().properties.len(),
        1,
        "merge fills missing values"
    );

    let created = style.create_style().unwrap();
    // gtk_style_new binds a fresh style context (probe gtk3-s03 legacy3 create_style|context).
    assert!(created.has_context());
    let mut scanner = RcScanner::new();
    assert!(
        style.parse(None, &mut scanner).is_none(),
        "GTK3's base class has no parser"
    );
    let context = StyleContext::new_standalone().unwrap();
    style.apply_to_context(&context).unwrap();
}

#[test]
fn style_provider_values_icon_factory_and_properties() {
    let types = WidgetPathTypes::new();
    let widget_type = types.register("GtkWidget", None).unwrap();
    let label_type = types.register("GtkLabel", Some(&widget_type)).unwrap();
    let other_type = types.register("GtkOther", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&label_type).unwrap();
    let spec = StylePropertySpec {
        name: "border-width".to_owned(),
        default: StyleValue::Number(0.0),
    };

    let empty = StyleProvider::default();
    assert!(empty.get_style(&path).unwrap().is_none());
    assert!(empty.get_icon_factory(&path).unwrap().is_none());
    assert!(
        empty
            .get_style_property(&path, WidgetPathState::NORMAL, &widget_type, &spec)
            .unwrap()
            .is_none()
    );

    let values = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    values
        .set_property(
            "border-width",
            WidgetPathState::NORMAL,
            StyleValue::Number(BORDER_WIDTH),
        )
        .unwrap();
    let provider = StyleProvider::with_values(values, None);
    assert!(provider.get_style(&path).unwrap().is_some());
    assert!(provider.get_icon_factory(&path).unwrap().is_none());
    assert!(matches!(
        provider.get_style_property(&path, WidgetPathState::NORMAL, &widget_type, &spec),
        Ok(Some(StyleValue::Number(width))) if width == BORDER_WIDTH
    ));
    assert!(
        provider
            .get_style_property(&path, WidgetPathState::NORMAL, &other_type, &spec)
            .is_err(),
        "the owner type must be an ancestor of the path type"
    );
    let unknown = StylePropertySpec {
        name: "smoke-unknown".to_owned(),
        default: StyleValue::Bool(false),
    };
    assert!(
        provider
            .get_style_property(&path, WidgetPathState::NORMAL, &widget_type, &unknown)
            .unwrap()
            .is_none()
    );
    let context = StyleContext::new_standalone().unwrap();
    provider.apply_to_context(&context, &path).unwrap();
}

#[test]
fn theming_engine_registry_queries_and_properties() {
    let context = StyleContext::new_standalone().unwrap();
    context.add_class("smoke-class").unwrap();
    let engines = ThemingEngines::default();
    let default = engines
        .load(None, &context)
        .unwrap()
        .expect("default engine");
    assert!(default.name().is_none());
    assert!(engines.load(Some("smoke"), &context).unwrap().is_none());
    let engine = ThemingEngine::new(Some("smoke"), &context, Rc::new(SmokeEngine)).unwrap();
    assert!(ThemingEngine::new(Some(""), &context, Rc::new(SmokeEngine)).is_err());
    engines.register(&engine);
    let loaded = engines
        .load(Some("smoke"), &context)
        .unwrap()
        .expect("registered");
    assert_eq!(loaded.name().as_deref(), Some("smoke"));

    assert_eq!(engine.get_state(), context.get_state());
    assert!(engine.has_class("smoke-class") && !engine.has_class("other"));
    assert!(engine.has_region("row").is_none());
    assert_eq!(engine.get_direction(), context.get_direction());
    assert_eq!(engine.get_junction_sides(), context.get_junction_sides());
    assert!(engine.get_path().is_some() == context.get_path().is_some());
    assert!(!engine.state_is_running(LegacyStyleState::Prelight).unwrap());
    assert!(engine.get_color(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_background_color(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_border_color(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_border(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_padding(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_margin(WidgetPathState::NORMAL).is_ok());
    assert!(engine.get_font(WidgetPathState::NORMAL).is_ok());
    assert!(
        engine.get_screen().is_none(),
        "a standalone context has no screen"
    );
    assert!(
        engine
            .get_property("color", WidgetPathState::NORMAL)
            .is_ok()
    );
    assert_eq!(
        engine
            .get(WidgetPathState::NORMAL, &["color", "border-top-width"])
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        engine
            .get_valist(WidgetPathState::NORMAL, &["color"])
            .unwrap()
            .len(),
        1
    );
    assert!(engine.lookup_color("smoke-missing").unwrap().is_none());

    let registry = StylePropertyRegistry::new();
    let spec = StylePropertySpec {
        name: "glow".to_owned(),
        default: StyleValue::Number(1.0),
    };
    engines
        .register_property(&registry, "smoke", spec.clone(), None)
        .unwrap();
    let properties = StyleProperties::new(registry.clone());
    assert!(matches!(
        properties.get_property("-smoke-glow", WidgetPathState::NORMAL),
        Ok(StyleValue::Number(value)) if value == 1.0
    ));
    assert!(
        engines
            .register_property(&registry, "", spec, None)
            .is_err()
    );
}

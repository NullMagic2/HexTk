//! Module: hex_toolkit.tests.verify_smoke.s02.cells
//! Purpose: Smoke the renderer class type, the Combo, Pixbuf, Progress, Spin, Spinner, Text and
//! Toggle cell renderers, the tree drag source and destination of stores and TreeIter.
//! Created: 2026-11-16
//! Architecture: Renderers are plain objects whose notify names arrive through their changed
//! signal; each property round trip runs on a fresh renderer so side notifications of one
//! property never count for another. Drag tests use a list store and the row target.

use crate::fixture::NameLog;
use hex_toolkit::accessibility::CellAccessibleType;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::cell_renderer::{
    CellActivation, CellPaint, CellRenderContext, CellRenderer, CellRendererClass,
    CellRendererClassType, CellRendererCombo, CellRendererError, CellRendererMode,
    CellRendererPixbuf, CellRendererProgress, CellRendererSpin, CellRendererSpinner,
    CellRendererText, CellRendererToggle, CellResource, CellValue,
};
use hex_toolkit::color::{GdkRgba, RgbProfile};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnType, ColumnValue, TREE_MODEL_ROW_TARGET,
    TreeDragSelectionData,
};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_attributes::TextFontDescriptionValue;
use hex_toolkit::tree_path::TreePath;
use std::rc::Rc;
use std::sync::Arc;

/// GtkCellRendererText and GtkCellRendererToggle set xpad and ypad to 2 in their init.
const TEXT_CELL_PADDING: u32 = 2;
const MENU_ICON_SIZE: i32 = 1;
const PANGO_SCALE: i32 = 1024;
const FONT_POINTS: i32 = 12;
const PANGO_WRAP_CHAR: i32 = 1;
const PANGO_WEIGHT_BOLD: i32 = 700;
const PROGRESS_VALUE: i32 = 40;
const PROGRESS_OVER_MAXIMUM: i32 = 101;
const SPIN_DIGITS: u32 = 3;
const SPIN_CLIMB_RATE: f64 = 0.5;
const INDICATOR_SIZE: i32 = 12;
const TEXT_COLUMN: i32 = 1;
const WIDTH_CHARS: i32 = 8;
const WRAP_WIDTH: i32 = 100;
const TEXT_SCALE: f64 = 1.5;
const ICON_SIDE: u32 = 4;
const OPAQUE_RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const GDK_RED: GdkColor = GdkColor {
    pixel: 0,
    red: u16::MAX,
    green: 0,
    blue: 0,
};

/// A renderer class with every GtkCellRenderer default; it paints nothing.
struct PlainClass;

impl CellRendererClass for PlainClass {
    fn render(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        _activation: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        Ok(CellPaint::from_fills(Vec::new()))
    }
}

fn renderer_log(renderer: &CellRenderer) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    renderer.connect_changed(move |change| {
        for name in &change.properties {
            sink.push(name);
        }
    });
    log
}

fn string(value: &str) -> CellValue {
    CellValue::String(Some(value.to_owned()))
}

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    let surface = CpuSurface::new(dimensions, red).unwrap();
    Arc::new(ImagePixels::new(surface, RgbProfile::Srgb))
}

/// Asserts each named property reads back the GTK 3.24 default.
fn assert_defaults(renderer: &CellRenderer, defaults: &[(&str, CellValue)]) {
    for (name, value) in defaults {
        assert_eq!(&renderer.get_property(name).unwrap(), value, "{name}");
    }
}

/// Sets each property once on a fresh renderer, reads it back and counts one notify.
fn assert_round_trips(make: impl Fn() -> CellRenderer, values: &[(&str, CellValue)]) {
    for (name, value) in values {
        let renderer = make();
        let log = renderer_log(&renderer);
        renderer.set_property(name, value.clone()).unwrap();
        assert_eq!(&renderer.get_property(name).unwrap(), value, "{name}");
        assert_eq!(log.count(name), 1, "{name} notifies once");
    }
}

#[test]
fn cell_renderer_class_accessible_type() {
    let class_type = CellRendererClassType::new(Rc::new(PlainClass));
    let other = CellRendererClassType::new(Rc::new(PlainClass));
    assert!(class_type.same_class(&class_type.clone()));
    assert!(!class_type.same_class(&other));
    let default = class_type.accessible_type();
    assert!(default.same_type(&class_type.accessible_type()));

    let derived = CellAccessibleType::renderer().derive(|| Ok(None));
    class_type.set_accessible_type(&derived);
    assert!(class_type.accessible_type().same_type(&derived));
    assert!(!class_type.accessible_type().same_type(&default));
    assert!(
        !other.accessible_type().same_type(&derived),
        "the accessible type belongs to one class"
    );
    let renderer = CellRenderer::new_for_class(&class_type);
    assert!(renderer.class_type().same_class(&class_type));
    drop(renderer);
    assert!(class_type.accessible_type().same_type(&derived));
}

#[test]
fn cell_renderer_text_defaults() {
    let text = CellRendererText::new();
    let renderer = text.renderer();
    assert_eq!(renderer.get_alignment().0, 0.0, "text cells start left");
    assert_defaults(
        &renderer,
        &[
            ("xpad", CellValue::U32(TEXT_CELL_PADDING)),
            ("ypad", CellValue::U32(TEXT_CELL_PADDING)),
            ("mode", CellValue::Mode(CellRendererMode::Inert)),
            ("text", CellValue::String(None)),
            ("attributes", CellValue::TextRuns(None)),
            ("placeholder-text", CellValue::String(None)),
            ("editable", CellValue::Bool(false)),
            ("editable-set", CellValue::Bool(false)),
            ("foreground-set", CellValue::Bool(false)),
            ("background-set", CellValue::Bool(false)),
            ("size", CellValue::I32(0)),
            ("size-points", CellValue::F64(0.0)),
            ("size-set", CellValue::Bool(false)),
            ("scale", CellValue::F64(1.0)),
            ("scale-set", CellValue::Bool(false)),
            ("rise", CellValue::I32(0)),
            ("rise-set", CellValue::Bool(false)),
            ("alignment", CellValue::I32(0)),
            ("align-set", CellValue::Bool(false)),
            ("ellipsize", CellValue::I32(0)),
            ("ellipsize-set", CellValue::Bool(false)),
            ("width-chars", CellValue::I32(-1)),
            ("max-width-chars", CellValue::I32(-1)),
            ("wrap-width", CellValue::I32(-1)),
            ("wrap-mode", CellValue::I32(PANGO_WRAP_CHAR)),
            ("single-paragraph-mode", CellValue::Bool(false)),
            ("family", CellValue::String(None)),
            ("family-set", CellValue::Bool(false)),
            ("style-set", CellValue::Bool(false)),
            ("variant-set", CellValue::Bool(false)),
            ("weight-set", CellValue::Bool(false)),
            ("stretch-set", CellValue::Bool(false)),
            ("language", CellValue::String(None)),
            ("language-set", CellValue::Bool(false)),
            ("underline-set", CellValue::Bool(false)),
            ("strikethrough", CellValue::Bool(false)),
            ("strikethrough-set", CellValue::Bool(false)),
        ],
    );
    for name in [
        "style",
        "variant",
        "weight",
        "stretch",
        "underline",
        "font",
        "font-desc",
        "foreground-rgba",
        "background-rgba",
        "foreground-gdk",
        "background-gdk",
    ] {
        assert!(renderer.get_property(name).is_ok(), "{name} is readable");
    }
    for name in ["markup", "foreground", "background"] {
        assert!(renderer.get_property(name).is_err(), "{name} is write-only");
    }
}

#[test]
fn cell_renderer_text_round_trips() {
    let make = || CellRendererText::new().renderer();
    let runs = CellValue::TextRuns(Some(Rc::new(Vec::new())));
    let font = TextFontDescriptionValue::from_string("Serif 9").unwrap();
    assert_round_trips(
        make,
        &[
            ("text", string("cell")),
            ("attributes", runs),
            ("placeholder-text", string("empty")),
            ("editable", CellValue::Bool(true)),
            ("editable-set", CellValue::Bool(true)),
            ("foreground-rgba", CellValue::Rgba(Some(OPAQUE_RED))),
            ("foreground-gdk", CellValue::Color(Some(GDK_RED))),
            ("foreground-set", CellValue::Bool(true)),
            ("background-rgba", CellValue::Rgba(Some(OPAQUE_RED))),
            ("background-gdk", CellValue::Color(Some(GDK_RED))),
            ("background-set", CellValue::Bool(true)),
            ("font-desc", CellValue::FontDescription(Some(font))),
            ("size", CellValue::I32(FONT_POINTS * PANGO_SCALE)),
            ("size-points", CellValue::F64(f64::from(FONT_POINTS))),
            ("size-set", CellValue::Bool(true)),
            ("scale", CellValue::F64(TEXT_SCALE)),
            ("scale-set", CellValue::Bool(true)),
            ("rise", CellValue::I32(PANGO_SCALE)),
            ("rise-set", CellValue::Bool(true)),
            ("align-set", CellValue::Bool(true)),
            ("ellipsize-set", CellValue::Bool(true)),
            ("family", string("Serif")),
            ("family-set", CellValue::Bool(true)),
            ("style-set", CellValue::Bool(true)),
            ("variant-set", CellValue::Bool(true)),
            ("weight-set", CellValue::Bool(true)),
            ("stretch-set", CellValue::Bool(true)),
            ("language", string("fr")),
            ("language-set", CellValue::Bool(true)),
            ("underline-set", CellValue::Bool(true)),
            ("strikethrough", CellValue::Bool(true)),
            ("strikethrough-set", CellValue::Bool(true)),
        ],
    );

    // GTK 3.24 notifies these explicit-notify properties only through their -set flag or not
    // at all, so only the value is asserted.
    for (name, value) in [
        ("alignment", CellValue::I32(1)),
        ("ellipsize", CellValue::I32(3)),
        ("width-chars", CellValue::I32(WIDTH_CHARS)),
        ("max-width-chars", CellValue::I32(WIDTH_CHARS)),
        ("wrap-width", CellValue::I32(WRAP_WIDTH)),
        ("wrap-mode", CellValue::I32(0)),
        ("single-paragraph-mode", CellValue::Bool(true)),
    ] {
        let renderer = make();
        renderer.set_property(name, value.clone()).unwrap();
        assert_eq!(renderer.get_property(name).unwrap(), value, "{name}");
    }

    // Typed font fields read back their own representation; the flag follows the field.
    for (name, value, flag) in [
        ("style", CellValue::I32(2), "style-set"),
        ("variant", CellValue::I32(1), "variant-set"),
        ("weight", CellValue::I32(PANGO_WEIGHT_BOLD), "weight-set"),
        ("stretch", CellValue::I32(2), "stretch-set"),
        ("underline", CellValue::I32(1), "underline-set"),
    ] {
        let renderer = make();
        let default = renderer.get_property(name).unwrap();
        let log = renderer_log(&renderer);
        renderer.set_property(name, value).unwrap();
        assert_ne!(renderer.get_property(name).unwrap(), default, "{name}");
        assert_eq!(renderer.get_property(flag).unwrap(), CellValue::Bool(true));
        assert_eq!(log.count(name), 1, "{name} notifies once");
    }
}

#[test]
fn cell_renderer_text_write_only_and_side_effects() {
    let text = CellRendererText::new();
    let renderer = text.renderer();
    let log = renderer_log(&renderer);
    renderer
        .set_property("markup", string("<b>bold</b>"))
        .unwrap();
    // GObject never notifies the write-only markup (gtk-k06 renderer_props.c).
    assert_eq!(log.count("markup"), 0);
    assert_eq!(renderer.get_property("text").unwrap(), string("bold"));
    assert!(matches!(
        renderer.get_property("attributes").unwrap(),
        CellValue::TextRuns(Some(_))
    ));
    renderer.set_property("text", string("plain")).unwrap();
    assert_eq!(renderer.get_property("text").unwrap(), string("plain"));

    renderer.set_property("foreground", string("red")).unwrap();
    // The write-only foreground is never notified itself (gtk-k06 renderer_props.c).
    assert_eq!(log.count("foreground"), 0);
    assert_eq!(
        renderer.get_property("foreground-rgba").unwrap(),
        CellValue::Rgba(Some(OPAQUE_RED))
    );
    assert_eq!(
        renderer.get_property("foreground-set").unwrap(),
        CellValue::Bool(true)
    );
    renderer.set_property("background", string("red")).unwrap();
    assert_eq!(log.count("background"), 0);
    assert_eq!(
        renderer.get_property("background-gdk").unwrap(),
        CellValue::Color(Some(GDK_RED))
    );
    renderer
        .set_property("foreground", CellValue::String(None))
        .unwrap();
    assert_eq!(
        renderer.get_property("foreground-set").unwrap(),
        CellValue::Bool(false),
        "a None color clears the set flag"
    );

    text.set_editable(true).unwrap();
    assert_eq!(
        renderer.get_property("editable-set").unwrap(),
        CellValue::Bool(true)
    );
    assert_eq!(renderer.snapshot().mode, CellRendererMode::Editable);
    renderer
        .set_property("font", string("Sans Bold 12"))
        .unwrap();
    assert_eq!(log.count("font"), 1);
    assert_eq!(
        renderer.get_property("weight-set").unwrap(),
        CellValue::Bool(true)
    );
    assert_eq!(
        renderer.get_property("size-points").unwrap(),
        CellValue::F64(f64::from(FONT_POINTS))
    );

    assert!(renderer.set_property("text", CellValue::I32(0)).is_err());
    assert!(
        renderer
            .set_property("wrap-mode", CellValue::I32(PANGO_WEIGHT_BOLD))
            .is_err()
    );
    assert!(
        renderer
            .set_property("width-chars", CellValue::I32(-2))
            .is_err()
    );
    assert_eq!(
        renderer.get_property("text").unwrap(),
        string("plain"),
        "refused values keep the old state"
    );
}

#[test]
fn cell_renderer_text_fixed_height_from_font() {
    let text = CellRendererText::new();
    let renderer = text.renderer();
    renderer.set_fixed_size(10, 20).unwrap();
    text.set_fixed_height_from_font(-1).unwrap();
    assert_eq!(renderer.get_fixed_size(), (10, -1), "-1 unsets the height");
    text.set_fixed_height_from_font(2).unwrap();
    assert!(text.set_fixed_height_from_font(0).is_err());
    assert!(text.set_fixed_height_from_font(-2).is_err());
    text.set_text(Some("value")).unwrap();
    assert_eq!(text.snapshot().text.as_deref(), Some("value"));
}

#[test]
fn cell_renderer_combo_defaults_and_round_trips() {
    let combo = CellRendererCombo::new();
    let renderer = combo.renderer();
    assert_defaults(
        &renderer,
        &[
            ("has-entry", CellValue::Bool(true)),
            ("text-column", CellValue::I32(-1)),
            ("model", CellValue::Resource(CellResource::Model(None))),
            ("xpad", CellValue::U32(TEXT_CELL_PADDING)),
            ("text", CellValue::String(None)),
        ],
    );
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
    let model = CellValue::Resource(CellResource::Model(Some(store.model().clone())));
    assert_round_trips(
        || CellRendererCombo::new().renderer(),
        &[
            ("has-entry", CellValue::Bool(false)),
            ("text-column", CellValue::I32(TEXT_COLUMN)),
            ("model", model.clone()),
        ],
    );

    let log = renderer_log(&renderer);
    renderer.set_property("model", model.clone()).unwrap();
    renderer.set_property("model", model).unwrap();
    assert_eq!(log.count("model"), 2, "model is not explicit-notify in GTK");
    assert!(
        renderer
            .set_property("text-column", CellValue::I32(-2))
            .is_err()
    );
    assert!(
        renderer
            .set_property("has-entry", CellValue::I32(0))
            .is_err()
    );
    renderer
        .set_property("model", CellValue::Resource(CellResource::Model(None)))
        .unwrap();
    assert_eq!(log.count("model"), 3);
    let changed = combo.connect_changed(|_| {});
    assert!(combo.disconnect(changed));
}

#[test]
fn cell_renderer_pixbuf_defaults_and_round_trips() {
    let renderer = CellRendererPixbuf::new().renderer();
    assert_defaults(
        &renderer,
        &[
            ("pixbuf", CellValue::Resource(CellResource::Pixels(None))),
            (
                "pixbuf-expander-open",
                CellValue::Resource(CellResource::Pixels(None)),
            ),
            (
                "pixbuf-expander-closed",
                CellValue::Resource(CellResource::Pixels(None)),
            ),
            ("icon-name", CellValue::String(None)),
            ("stock-id", CellValue::String(None)),
            ("gicon", CellValue::Resource(CellResource::Gicon(None))),
            ("surface", CellValue::Resource(CellResource::Surface(None))),
            ("stock-size", CellValue::U32(MENU_ICON_SIZE as u32)),
            ("stock-detail", CellValue::String(None)),
            ("follow-state", CellValue::Bool(true)),
        ],
    );
    let image = pixels();
    let names: Arc<[Arc<str>]> = Arc::from(vec![Arc::from("edit-copy")]);
    let surface = Arc::new(image.surface().clone());
    assert_round_trips(
        || CellRendererPixbuf::new().renderer(),
        &[
            (
                "pixbuf",
                CellValue::Resource(CellResource::Pixels(Some(image.clone()))),
            ),
            (
                "pixbuf-expander-open",
                CellValue::Resource(CellResource::Pixels(Some(image.clone()))),
            ),
            (
                "pixbuf-expander-closed",
                CellValue::Resource(CellResource::Pixels(Some(image.clone()))),
            ),
            ("icon-name", string("edit-copy")),
            ("stock-id", string("gtk-copy")),
            (
                "gicon",
                CellValue::Resource(CellResource::Gicon(Some(Arc::new(ImageGicon::Themed(
                    names,
                ))))),
            ),
            (
                "surface",
                CellValue::Resource(CellResource::Surface(Some(surface))),
            ),
            ("stock-size", CellValue::U32(0)),
            ("stock-detail", string("detail")),
            ("follow-state", CellValue::Bool(false)),
        ],
    );

    let log = renderer_log(&renderer);
    renderer
        .set_property("icon-name", string("edit-copy"))
        .unwrap();
    renderer
        .set_property(
            "pixbuf",
            CellValue::Resource(CellResource::Pixels(Some(image))),
        )
        .unwrap();
    assert_eq!(
        renderer.get_property("icon-name").unwrap(),
        CellValue::String(None),
        "one image source at a time"
    );
    assert_eq!(log.count("icon-name"), 2, "the replaced source notifies");
    assert!(
        renderer
            .set_property("follow-state", CellValue::I32(1))
            .is_err()
    );
}

#[test]
fn cell_renderer_progress_defaults_and_round_trips() {
    let renderer = CellRendererProgress::new().renderer();
    assert_defaults(
        &renderer,
        &[
            ("value", CellValue::I32(0)),
            ("pulse", CellValue::I32(-1)),
            ("text", CellValue::String(None)),
            ("text-xalign", CellValue::F32(0.5)),
            ("text-yalign", CellValue::F32(0.5)),
            ("inverted", CellValue::Bool(false)),
        ],
    );
    assert_round_trips(
        || CellRendererProgress::new().renderer(),
        &[
            ("value", CellValue::I32(PROGRESS_VALUE)),
            ("pulse", CellValue::I32(1)),
            ("text", string("40 %")),
            ("text-xalign", CellValue::F32(0.0)),
            ("text-yalign", CellValue::F32(1.0)),
            ("inverted", CellValue::Bool(true)),
        ],
    );
    assert!(
        renderer
            .set_property("value", CellValue::I32(PROGRESS_OVER_MAXIMUM))
            .is_err()
    );
    assert!(renderer.set_property("pulse", CellValue::I32(-2)).is_err());
    assert!(
        renderer
            .set_property("text-xalign", CellValue::F32(2.0))
            .is_err()
    );
    assert_eq!(renderer.get_property("value").unwrap(), CellValue::I32(0));
}

#[test]
fn cell_renderer_spin_defaults_and_round_trips() {
    let renderer = CellRendererSpin::new().renderer();
    assert_defaults(
        &renderer,
        &[
            (
                "adjustment",
                CellValue::Resource(CellResource::Adjustment(None)),
            ),
            ("climb-rate", CellValue::F64(0.0)),
            ("digits", CellValue::U32(0)),
            ("xpad", CellValue::U32(TEXT_CELL_PADDING)),
        ],
    );
    let adjustment = Adjustment::new(1.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap();
    assert_round_trips(
        || CellRendererSpin::new().renderer(),
        &[
            (
                "adjustment",
                CellValue::Resource(CellResource::Adjustment(Some(adjustment))),
            ),
            ("climb-rate", CellValue::F64(SPIN_CLIMB_RATE)),
            ("digits", CellValue::U32(SPIN_DIGITS)),
        ],
    );
    assert!(
        renderer
            .set_property("climb-rate", CellValue::F64(-1.0))
            .is_err()
    );
    assert!(
        renderer
            .set_property("digits", CellValue::U32(100))
            .is_err()
    );
}

#[test]
fn cell_renderer_spinner_defaults_and_round_trips() {
    let renderer = CellRendererSpinner::new().renderer();
    assert_defaults(
        &renderer,
        &[
            ("active", CellValue::Bool(false)),
            ("pulse", CellValue::U32(0)),
            ("size", CellValue::I32(MENU_ICON_SIZE)),
        ],
    );
    assert_round_trips(
        || CellRendererSpinner::new().renderer(),
        &[
            ("active", CellValue::Bool(true)),
            ("pulse", CellValue::U32(1)),
            ("size", CellValue::I32(MENU_ICON_SIZE + 1)),
        ],
    );
    assert!(renderer.set_property("size", CellValue::I32(-1)).is_err());
    assert!(renderer.set_property("active", CellValue::U32(1)).is_err());
}

#[test]
fn cell_renderer_toggle_defaults_methods_and_round_trips() {
    let toggle = CellRendererToggle::new();
    let renderer = toggle.renderer();
    assert!(!toggle.get_active());
    assert!(toggle.get_activatable());
    assert!(!toggle.get_radio());
    assert!(renderer.is_activatable());
    assert_defaults(
        &renderer,
        &[
            ("active", CellValue::Bool(false)),
            ("activatable", CellValue::Bool(true)),
            ("inconsistent", CellValue::Bool(false)),
            ("indicator-size", CellValue::I32(0)),
            ("radio", CellValue::Bool(false)),
            ("xpad", CellValue::U32(TEXT_CELL_PADDING)),
            ("ypad", CellValue::U32(TEXT_CELL_PADDING)),
        ],
    );
    assert_round_trips(
        || CellRendererToggle::new().renderer(),
        &[
            ("active", CellValue::Bool(true)),
            ("activatable", CellValue::Bool(false)),
            ("inconsistent", CellValue::Bool(true)),
            ("indicator-size", CellValue::I32(INDICATOR_SIZE)),
            ("radio", CellValue::Bool(true)),
        ],
    );

    let log = renderer_log(&renderer);
    toggle.set_active(true).unwrap();
    toggle.set_activatable(false).unwrap();
    toggle.set_activatable(false).unwrap();
    toggle.set_radio(true).unwrap();
    assert!(toggle.get_active() && toggle.get_radio() && !toggle.get_activatable());
    assert_eq!(log.count("active"), 1);
    assert_eq!(
        log.count("activatable"),
        1,
        "an equal activatable stays quiet"
    );
    assert!(
        renderer
            .set_property("indicator-size", CellValue::I32(-1))
            .is_err()
    );
    let toggled = toggle.connect_toggled(|_| {});
    assert!(toggle.disconnect_toggled(toggled));
}

#[test]
fn tree_drag_source_and_dest_on_list_store() {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for text in ["first", "second"] {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(text.to_owned())))
            .unwrap();
    }
    let model = store.model();
    let first = TreePath::from_indices(&[0]).unwrap();
    let end = TreePath::from_indices(&[2]).unwrap();
    assert!(model.row_draggable(&first).unwrap());

    let target = SelectionTarget::new(TREE_MODEL_ROW_TARGET).unwrap();
    let mut selection = TreeDragSelectionData::new(target);
    assert!(
        !model.row_drop_possible(&end, &selection).unwrap(),
        "an empty selection carries no row"
    );
    assert!(model.drag_data_get(&first, &mut selection).unwrap());
    assert!(model.row_drop_possible(&end, &selection).unwrap());
    assert!(model.drag_data_received(&end, &selection).unwrap());
    assert_eq!(model.len(), 3);
    let mut iter = ColumnIter::invalid();
    assert!(model.get_iter(&mut iter, &end).unwrap());
    assert!(matches!(
        model.get_value(&iter, 0).unwrap(),
        ColumnValue::String(Some(text)) if text == "first"
    ));
    assert!(model.drag_data_delete(&first).unwrap());
    assert_eq!(model.len(), 2);
    let missing = TreePath::from_indices(&[9]).unwrap();
    assert!(!model.drag_data_delete(&missing).unwrap());

    let other = SelectionTarget::new("text/plain").unwrap();
    let mut foreign = TreeDragSelectionData::new(other);
    assert!(!model.drag_data_get(&first, &mut foreign).unwrap());
    assert!(!model.row_drop_possible(&end, &foreign).unwrap());
    assert!(!model.drag_data_received(&end, &foreign).unwrap());
}

#[test]
fn tree_iter_copy_and_free() {
    let store = ColumnListStore::new(&[ColumnType::I32]).unwrap();
    let iter = store.append().unwrap();
    let copy = iter;
    assert_eq!(copy, iter);
    assert!(store.iter_is_valid(&copy));
    let mut freed = copy;
    freed.invalidate();
    assert!(!store.iter_is_valid(&freed));
    assert!(store.iter_is_valid(&iter), "the original survives its copy");
    assert!(!store.iter_is_valid(&ColumnIter::invalid()));
}

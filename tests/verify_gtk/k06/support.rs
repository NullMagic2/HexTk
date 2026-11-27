//! Module: hex_toolkit.tests.verify_gtk.k06.support
//! Purpose: Share the gtk-k06 renderer classes, renderer states and value printers of the cell,
//! combo box and app chooser sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k06/*.c) name renderer classes "text", "toggle",
//! "pixbuf", "progress", "spinner", "accel", "combo" and "spin" and place a renderer alone, in
//! a mapped tree view column ("viewed") or orphaned by that view's destroy. Values print the
//! way the probes print them: enums as integers, colours as gdk_rgba_to_string, GdkColor as
//! "r,g,b", fonts as pango_font_description_to_string, "null" for none.

use crate::sweep::{Phase, Placed, Scene};
use hex_toolkit::cell_renderer::{
    CellRenderer, CellRendererAccel, CellRendererCombo, CellRendererMode, CellRendererPixbuf,
    CellRendererProgress, CellRendererSpin, CellRendererSpinner, CellRendererText,
    CellRendererToggle, CellResource, CellValue,
};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::column_store::{ColumnListStore, ColumnType};
use hex_toolkit::text_attributes::{
    TextFontStretch, TextFontStyle, TextFontVariant, TextTagValue, TextUnderline,
};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

pub const RENDERER_STATES: [&str; 3] = ["alone", "viewed", "orphaned"];
const RGBA_CHANNEL: f64 = 255.0;
/// gdk_rgba_to_string writes rgb() above this alpha and rgba() with %g otherwise.
const OPAQUE_ALPHA: f64 = 0.999;

/// A fresh renderer of the probe's class name.
pub fn renderer_of(class: &str) -> CellRenderer {
    match class {
        "text" => CellRendererText::new().renderer(),
        "toggle" => CellRendererToggle::new().renderer(),
        "pixbuf" => CellRendererPixbuf::new().renderer(),
        "progress" => CellRendererProgress::new().renderer(),
        "spinner" => CellRendererSpinner::new().renderer(),
        "accel" => CellRendererAccel::new().renderer(),
        "combo" => CellRendererCombo::new().renderer(),
        "spin" => CellRendererSpin::new().renderer(),
        other => panic!("no renderer class {other}"),
    }
}

/// Puts the renderer into the probe's state: alone, packed into a column of a mapped tree view
/// over a one-column string list, or packed and orphaned by the view's destroy.
pub fn place_renderer(scene: &Scene, renderer: &CellRenderer, state: &str) -> Option<Placed> {
    if state == "alone" {
        return None;
    }
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let view = TreeView::new_with_model(store.model()).unwrap();
    let column = TreeViewColumn::new().unwrap();
    column.pack_start(renderer, true).unwrap();
    view.append_column(&column).unwrap();
    let phase = if state == "viewed" {
        Phase::Mapped
    } else {
        Phase::Destroyed
    };
    Some(scene.place(&OwnedWidget::new(view), phase))
}

/// gdk_rgba_to_string.
pub fn show_rgba(color: &GdkRgba) -> String {
    let channel = |value: f64| (0.5 + value.clamp(0.0, 1.0) * RGBA_CHANNEL) as i32;
    let (r, g, b) = (
        channel(color.red),
        channel(color.green),
        channel(color.blue),
    );
    if color.alpha > OPAQUE_ALPHA {
        format!("rgb({r},{g},{b})")
    } else {
        format!("rgba({r},{g},{b},{})", color.alpha)
    }
}

fn style_number(value: &TextTagValue) -> Option<i32> {
    Some(match value {
        TextTagValue::Style(style) => match style {
            TextFontStyle::Normal => 0,
            TextFontStyle::Oblique => 1,
            TextFontStyle::Italic => 2,
            TextFontStyle::Other(value) => *value,
        },
        TextTagValue::Variant(variant) => match variant {
            TextFontVariant::Normal => 0,
            TextFontVariant::SmallCaps => 1,
            TextFontVariant::AllSmallCaps => 2,
            TextFontVariant::PetiteCaps => 3,
            TextFontVariant::AllPetiteCaps => 4,
            TextFontVariant::Unicase => 5,
            TextFontVariant::TitleCaps => 6,
            TextFontVariant::Other(value) => *value,
        },
        TextTagValue::Stretch(stretch) => match stretch {
            TextFontStretch::UltraCondensed => 0,
            TextFontStretch::ExtraCondensed => 1,
            TextFontStretch::Condensed => 2,
            TextFontStretch::SemiCondensed => 3,
            TextFontStretch::Normal => 4,
            TextFontStretch::SemiExpanded => 5,
            TextFontStretch::Expanded => 6,
            TextFontStretch::ExtraExpanded => 7,
            TextFontStretch::UltraExpanded => 8,
            TextFontStretch::Other(value) => *value,
        },
        TextTagValue::Underline(underline) => match underline {
            TextUnderline::None => 0,
            TextUnderline::Single => 1,
            TextUnderline::Double => 2,
            TextUnderline::Low => 3,
            TextUnderline::Error => 4,
            TextUnderline::SingleLine => 5,
            TextUnderline::DoubleLine => 6,
            TextUnderline::ErrorLine => 7,
        },
        _ => return None,
    })
}

/// A renderer property value as the probe prints it; kind is the probe's type column ("flags"
/// prints hex).
pub fn show_cell(value: &CellValue, kind: &str) -> String {
    match value {
        CellValue::Bool(value) => value.to_string(),
        CellValue::I32(value) => value.to_string(),
        CellValue::U32(value) if kind == "flags" => format!("{value:#x}"),
        CellValue::U32(value) => value.to_string(),
        CellValue::F32(value) => format!("{value:.3}"),
        CellValue::F64(value) => format!("{value:.3}"),
        CellValue::String(value) => value.clone().unwrap_or_else(|| "null".to_owned()),
        CellValue::Rgba(value) => value.as_ref().map_or("null".to_owned(), show_rgba),
        CellValue::Color(value) => value.map_or("null".to_owned(), |color| {
            format!("{},{},{}", color.red, color.green, color.blue)
        }),
        CellValue::Mode(mode) => (*mode as i32).to_string(),
        CellValue::FontDescription(value) => value
            .as_ref()
            .map_or("null".to_owned(), |font| font.to_description_string()),
        CellValue::TextStyle(value) => match style_number(value) {
            Some(number) => number.to_string(),
            None => format!("{value:?}"),
        },
        CellValue::Resource(resource) => {
            let present = match resource {
                CellResource::Model(value) => value.is_some(),
                CellResource::Adjustment(value) => value.is_some(),
                CellResource::Pixels(value) => value.is_some(),
                CellResource::Gicon(value) => value.is_some(),
                CellResource::Surface(value) => value.is_some(),
            };
            if present { "object" } else { "null" }.to_owned()
        }
        CellValue::TextRuns(value) => if value.is_some() { "boxed" } else { "null" }.to_owned(),
    }
}

/// Renderer notify names in emission order, taken in batches like the probes' notify lists.
pub struct CellNotes(Rc<RefCell<Vec<&'static str>>>);

impl CellNotes {
    pub fn watch(renderer: &CellRenderer) -> Self {
        let names = Rc::new(RefCell::new(Vec::new()));
        let sink = names.clone();
        renderer.connect_notify(None, move |notify| sink.borrow_mut().push(notify.name));
        Self(names)
    }

    pub fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

/// The probes' mode integers (GtkCellRendererMode).
pub fn mode_of(number: i32) -> CellRendererMode {
    match number {
        1 => CellRendererMode::Activatable,
        2 => CellRendererMode::Editable,
        _ => CellRendererMode::Inert,
    }
}

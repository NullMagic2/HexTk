//! Module: hex_toolkit.tests.verify_smoke.fixes.entry
//! Purpose: Regression tests for the entry group: an Entry whose font attribute covers only part
//! of its text lays out, scrolls, selects, paints and hit-tests one run per attribute piece;
//! EntryCompletion set_model(None) clears its view without notify::model; ToolItemGroup
//! set_label always replaces the label widget and notifies label.
//! Created: 2026-11-17
//! Architecture: Entries use the fixture's one-face font map, so a plain, a wholly and a partly
//! attributed Entry of one text compare exactly: the small run matches the plain layout and the
//! large run the wholly attributed one. Paint checks diff two offscreen renders; the hit test
//! clicks through XTEST on an Xvfb toplevel.

use crate::fixes::{Request, xdotool};
use crate::fixture::{
    NATIVE_TIMEOUT, NameLog, OffscreenHost, bind_text_services, on_scenario_stack,
    open_runtime_display, pump_until,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::EntryCompletion;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextFontDescription, TextFontDescriptionValue, TextTagStyle,
    TextTagValue,
};
use hex_toolkit::text_layout::ShapedPieceLayout;
use hex_toolkit::tool_item::{ToolEnvironment, ToolItemGroup};
use hex_toolkit::widget::{LabelAttribute, LabelAttributes};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{OffscreenWindow, Window};
use hex_toolkit::x11::X11FocusTime;
use std::sync::Arc;

/// The attribute covers LARGE_START.. of ENTRY_TEXT at LARGE_POINTS; the fixture font is smaller.
const ENTRY_TEXT: &str = "small LARGE";
const LARGE_START: usize = 6;
const SMALL_WORD_END: usize = 5;
const LARGE_POINTS: i32 = 24;
/// Wide enough that the whole text shows without scrolling.
const WIDE_CHARS: i32 = 40;
/// Narrow enough that the cursor at the end scrolls the text.
const NARROW_CHARS: i32 = 3;
/// Exact layout positions of one face agree to rounding noise; pixels to one antialiased edge.
const LAYOUT_EPSILON: f64 = 1e-6;
const PIXEL_TOLERANCE: i64 = 1;
/// The click lands a quarter into the clicked grapheme, so its leading edge wins.
const CLICKED_BYTE: usize = 8;
const CLICK_FRACTION: f64 = 0.25;
const COMPLETION_WORDS: [&str; 3] = ["apple", "apricot", "banana"];
const COMPLETION_KEY: &str = "ap";
const COMPLETION_MATCHES: usize = 2;
const GROUP_LABEL: &str = "Group";
/// The unthemed selection paints nothing visible; these colors make it differ from the text.
const SELECTION_CSS: &str = "selection { background-color: #ff0000; color: #00ff00; }";

fn large_style() -> TextTagStyle {
    let description = TextFontDescription {
        size: LARGE_POINTS * TEXT_FONT_SCALE,
        ..TextFontDescription::default()
    };
    let value = TextFontDescriptionValue::new(description, &[TextAttributeKey::Size]).unwrap();
    let mut style = TextTagStyle::default();
    style
        .set_property("font-desc", TextTagValue::FontDescription(Some(value)))
        .unwrap();
    style
}

/// A shown Entry of ENTRY_TEXT; start None has no attribute, Some(start) a large font from start.
fn entry_from(start: Option<usize>, width_chars: i32) -> Entry {
    let entry = Entry::new(ENTRY_TEXT).unwrap();
    if let Some(start) = start {
        let attributes = LabelAttributes::new(&[LabelAttribute {
            start_byte: start,
            end_byte: usize::MAX,
            style: large_style(),
        }]);
        entry.set_attributes(Some(&attributes)).unwrap();
    }
    entry.set_width_chars(width_chars);
    entry.widget().show().unwrap();
    entry
}

/// Plain, wholly and partly attributed entries mapped together in one offscreen column.
struct Trio {
    host: OffscreenHost,
    column: OwnedWidget,
    plain: Entry,
    whole: Entry,
    partial: Entry,
}

impl Trio {
    fn map() -> Self {
        let host = OffscreenHost::new();
        let [plain, whole, partial] =
            [None, Some(0), Some(LARGE_START)].map(|start| entry_from(start, WIDE_CHARS));
        let boxed = WidgetBox::new(BoxOrientation::Vertical, 0);
        for entry in [&plain, &whole, &partial] {
            boxed
                .pack_start(OwnedWidget::new(entry.clone()), false, false, 0)
                .unwrap();
        }
        let column = OwnedWidget::new(boxed);
        host.map(&column);
        Self {
            host,
            column,
            plain,
            whole,
            partial,
        }
    }

    fn finish(self) {
        for entry in [&self.plain, &self.whole, &self.partial] {
            assert!(entry.take_render_error().is_none());
        }
        self.host.unmap_and_destroy(&self.column);
    }
}

fn layout_of(entry: &Entry) -> ShapedPieceLayout {
    entry
        .get_layout()
        .unwrap_or_else(|error| panic!("{error:?}: {:?}", entry.take_render_error()))
}

fn strong_x(layout: &ShapedPieceLayout, byte: usize) -> f64 {
    layout.line_cursor_positions(byte).unwrap().strong_x
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < LAYOUT_EPSILON,
        "{what}: {actual} against {expected}"
    );
}

#[test]
fn partial_font_entry_lays_out_one_piece_per_attribute_run() {
    on_scenario_stack(|| {
        let trio = Trio::map();
        let plain = layout_of(&trio.plain);
        let whole = layout_of(&trio.whole);
        let partial = layout_of(&trio.partial);
        assert_eq!(plain.pieces().len(), 1, "a uniform layout is one piece");
        assert_eq!(whole.pieces().len(), 1);
        let pieces = partial.pieces();
        assert_eq!(pieces.len(), 2, "one run per attribute piece");
        assert_eq!(pieces[0].bytes(), 0..LARGE_START);
        assert_eq!(pieces[1].bytes(), LARGE_START..ENTRY_TEXT.len());
        assert_eq!(partial.text(), ENTRY_TEXT);
        let size = |layout: &ShapedPieceLayout, piece: usize| {
            layout.pieces()[piece].layout().options().font_size
        };
        assert_eq!(
            size(&partial, 0),
            size(&plain, 0),
            "the small run keeps the font"
        );
        assert_eq!(
            size(&partial, 1),
            size(&whole, 0),
            "the large run takes the attribute"
        );
        assert!(size(&partial, 1) > size(&partial, 0));

        // The line box is the tallest run's, as a PangoLayoutLine's logical extents.
        let metrics = partial.line_metrics();
        assert_close(metrics.ascent, whole.line_metrics().ascent, "ascent");
        assert_close(metrics.descent, whole.line_metrics().descent, "descent");
        assert_close(partial.height(), whole.height(), "height");
        assert_close(partial.origin().y(), 0.0, "line box at the origin");

        // Both runs sit on one baseline; the large run starts where the small one ends.
        let baselines: Vec<f64> = pieces
            .iter()
            .map(|piece| piece.layout().lines()[0].run().options().baseline.y())
            .collect();
        assert_close(baselines[0], baselines[1], "shared baseline");
        assert_close(baselines[0], metrics.ascent, "baseline below the line top");
        let small = pieces[0].layout().lines()[0].width();
        assert_close(strong_x(&partial, LARGE_START), small, "run boundary");
        let large = pieces[1].layout().lines()[0].width();
        assert_close(partial.width(), small + large, "line width");
        assert!(trio.partial.get_layout_offsets().is_ok());
        trio.finish();
    });
}

#[test]
fn cursor_positions_follow_the_larger_font_run() {
    on_scenario_stack(|| {
        let trio = Trio::map();
        let plain = layout_of(&trio.plain);
        let whole = layout_of(&trio.whole);
        let partial = layout_of(&trio.partial);
        for byte in 0..=SMALL_WORD_END {
            let what = format!("small run cursor at {byte}");
            assert_close(strong_x(&partial, byte), strong_x(&plain, byte), &what);
        }
        let partial_start = strong_x(&partial, LARGE_START);
        let whole_start = strong_x(&whole, LARGE_START);
        let plain_start = strong_x(&plain, LARGE_START);
        for byte in LARGE_START..=ENTRY_TEXT.len() {
            let advance = strong_x(&partial, byte) - partial_start;
            let what = format!("large run cursor at {byte}");
            assert_close(advance, strong_x(&whole, byte) - whole_start, &what);
            if byte > LARGE_START {
                assert!(advance > strong_x(&plain, byte) - plain_start, "{what}");
                assert!(strong_x(&partial, byte) > strong_x(&partial, byte - 1));
            }
        }
        // Every cursor spans the whole line box, also in the small run.
        let box_height = partial.line_metrics().ascent - partial.line_metrics().descent;
        for byte in [0, SMALL_WORD_END, LARGE_START + 1, ENTRY_TEXT.len()] {
            let cursor = partial.line_cursor_positions(byte).unwrap();
            assert_close(cursor.top, 0.0, "cursor top");
            assert_close(cursor.height, box_height, "cursor height");
            assert_close(cursor.weak_x, cursor.strong_x, "one direction");
            assert_close(cursor.line_width, partial.width(), "cursor line width");
        }
        assert!(partial.line_cursor_positions(ENTRY_TEXT.len() + 1).is_err());
        trio.finish();
    });
}

/// One Entry alone in an offscreen toplevel whose renders the tests read back.
struct Painted {
    host: OffscreenWindow,
    entry: Entry,
}

impl Painted {
    fn map(start: Option<usize>, width_chars: i32) -> Self {
        let host = OffscreenWindow::new().unwrap();
        bind_text_services(&host.widget());
        let entry = entry_from(start, width_chars);
        host.set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        host.render().unwrap();
        assert!(entry.widget().get_mapped(), "the entry maps");
        Self { host, entry }
    }

    fn surface(&self) -> CpuSurface {
        self.host.render().unwrap();
        assert!(self.entry.take_render_error().is_none(), "the entry draws");
        let pixels = self.host.get_pixbuf().unwrap().expect("a rendered surface");
        pixels.surface().clone()
    }

    fn finish(self) {
        assert!(self.entry.take_render_error().is_none());
        self.host.widget().destroy();
        assert!(self.entry.widget().is_destroyed());
    }
}

/// Columns and rows, first and last, of every pixel that differs between two renders.
fn changed_extent(before: &CpuSurface, after: &CpuSurface) -> Option<([u32; 2], [u32; 2])> {
    let size = before.dimensions();
    assert_eq!(size, after.dimensions(), "renders of one size");
    let mut extent: Option<([u32; 2], [u32; 2])> = None;
    for y in 0..size.height() {
        for x in 0..size.width() {
            if before.pixel(x, y) == after.pixel(x, y) {
                continue;
            }
            extent = Some(match extent {
                None => ([x, x], [y, y]),
                Some((columns, rows)) => (
                    [columns[0].min(x), columns[1].max(x)],
                    [rows[0].min(y), rows[1].max(y)],
                ),
            });
        }
    }
    extent
}

fn assert_pixel_near(actual: u32, expected: f64, what: &str) {
    let expected = expected as i64;
    assert!(
        (i64::from(actual) - expected).abs() <= PIXEL_TOLERANCE,
        "{what}: pixel {actual}, expected {expected}"
    );
}

/// gtk_entry_adjust_scroll with the cursor at the end: the text's end meets the text area's
/// right edge. Returns the offset, the text area width and the end cursor's layout x.
fn end_scroll(start: Option<usize>) -> (i32, i32, f64) {
    let painted = Painted::map(start, NARROW_CHARS);
    painted.entry.editable().set_position(None);
    let _ = painted.surface();
    let offset = painted.entry.get_scroll_offset();
    let area = painted.entry.get_text_area().unwrap().width;
    let end = strong_x(&layout_of(&painted.entry), ENTRY_TEXT.len());
    painted.finish();
    (offset, area, end)
}

#[test]
fn scrolling_keeps_the_cursor_after_the_larger_run_visible() {
    on_scenario_stack(|| {
        let (plain_offset, _, _) = end_scroll(None);
        let (offset, area, end) = end_scroll(Some(LARGE_START));
        assert!(end > f64::from(area), "the text overflows: {end} > {area}");
        assert!(
            (f64::from(offset + area) - end).abs() <= PIXEL_TOLERANCE as f64,
            "the end cursor meets the right edge: offset {offset}, area {area}, end {end}"
        );
        assert!(
            offset > plain_offset,
            "the larger run scrolls further: {offset} > {plain_offset}"
        );
    });
}

#[test]
fn selection_over_either_run_spans_its_clusters_and_the_line_box() {
    on_scenario_stack(|| {
        let painted = Painted::map(Some(LARGE_START), WIDE_CHARS);
        let sheet =
            CssStylesheet::parse(SELECTION_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        let style = painted.entry.widget().get_style_context().unwrap();
        let _provider = style.add_provider(Arc::new(sheet));
        painted.entry.editable().set_editable(false);
        let before = painted.surface();
        let layout = layout_of(&painted.entry);
        let (x_offset, y_offset) = painted.entry.get_layout_offsets().unwrap();
        let top = f64::from(y_offset);
        let bottom = top + layout.line_metrics().ascent - layout.line_metrics().descent;
        let mut row_extents = Vec::new();
        for (start, end) in [(LARGE_START, ENTRY_TEXT.len()), (0, SMALL_WORD_END)] {
            painted.entry.editable().select_region(start, Some(end));
            let after = painted.surface();
            let (columns, rows) = changed_extent(&before, &after).expect("the selection paints");
            let left = f64::from(x_offset) + strong_x(&layout, start);
            let right = f64::from(x_offset) + strong_x(&layout, end);
            let what = format!("selection {start}..{end}");
            assert_pixel_near(columns[0], left.floor(), &format!("{what} left"));
            assert_pixel_near(columns[1], right.ceil() - 1.0, &format!("{what} right"));
            assert_pixel_near(rows[0], top.floor(), &format!("{what} top"));
            assert_pixel_near(rows[1], bottom.ceil() - 1.0, &format!("{what} bottom"));
            row_extents.push(rows);
            painted.entry.editable().select_region(0, Some(0));
        }
        assert_eq!(
            row_extents[0], row_extents[1],
            "both runs select the whole line box"
        );
        painted.finish();
    });
}

#[test]
fn click_in_the_larger_run_places_the_cursor_by_its_glyphs() {
    on_scenario_stack(|| {
        let (runtime, _init) = open_runtime_display("verify_smoke_fix_entry");
        let context = runtime.context();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        let entry = entry_from(Some(LARGE_START), WIDE_CHARS);
        window
            .set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(pump_until(&context, || window.widget().get_mapped()));
        let native = window.widget().get_window().expect("native window");
        context
            .wait_future(native.focus(X11FocusTime::current_time()), NATIVE_TIMEOUT)
            .expect("the focus request finishes")
            .expect("the focus request succeeds");
        assert!(
            pump_until(&context, || window.is_active()),
            "the toplevel activates"
        );

        let layout = layout_of(&entry);
        let request = Request::of(&entry.widget()).width;
        assert!(request.minimum > 0, "the entry requests a width");
        let (x_offset, y_offset) = entry.get_layout_offsets().unwrap();
        let allocation = entry.widget().allocation();
        let first = strong_x(&layout, CLICKED_BYTE);
        let next = strong_x(&layout, CLICKED_BYTE + 1);
        let x = f64::from(x_offset - allocation.x) + first + (next - first) * CLICK_FRACTION;
        let y = f64::from(y_offset - allocation.y) + layout.height() / 2.0;
        let (x, y) = entry
            .widget()
            .translate_coordinates(&window.widget(), x.round() as i32, y.round() as i32)
            .unwrap()
            .expect("the point is inside the toplevel");
        let id = native.native_window().id().to_string();
        let (column, row) = (x.to_string(), y.to_string());
        xdotool(&["mousemove", "--window", &id, &column, &row, "click", "1"]);
        assert!(
            pump_until(&context, || {
                entry.widget().has_focus() && entry.editable().get_position() == CLICKED_BYTE
            }),
            "the click at ({x}, {y}) puts the cursor at {CLICKED_BYTE}, not {}: {:?}",
            entry.editable().get_position(),
            entry.take_render_error()
        );
        window.widget().destroy();
        assert!(entry.widget().is_destroyed());
    });
}

#[test]
fn entry_completion_set_model_none_clears_the_view_without_notify() {
    on_scenario_stack(|| {
        let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
        for word in COMPLETION_WORDS {
            let iter = store.append().unwrap();
            store
                .set_value(&iter, 0, ColumnValue::String(Some(word.to_owned())))
                .unwrap();
        }
        let model: ColumnModel = store.model().clone();
        let completion = EntryCompletion::new().unwrap();
        let entry = Entry::new(COMPLETION_KEY).unwrap();
        completion.set_entry(Some(&entry)).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        completion.connect_property_notify(move |property| sink.push(property.name()));
        completion.set_model(Some(model.clone())).unwrap();
        completion.set_text_column(Some(0)).unwrap();
        completion.set_popup_completion(false).unwrap();
        let view = completion.popup_tree_view();
        let rows = || {
            view.get_model()
                .map(|model| model.iter_n_children(None).unwrap())
        };
        assert_eq!(rows(), None, "no key has been completed yet");
        assert_eq!(
            completion.complete().unwrap().matches().len(),
            COMPLETION_MATCHES
        );
        assert_eq!(
            rows(),
            Some(COMPLETION_MATCHES),
            "the view shows the matches"
        );

        log.clear();
        for _ in 0..2 {
            completion.set_model(None).unwrap();
            assert!(completion.get_model().is_none());
            assert_eq!(rows(), None, "the tree view model is cleared");
            assert!(completion.popup_control().is_none(), "popped down");
            assert_eq!(completion.compute_prefix(COMPLETION_KEY).unwrap(), None);
        }
        assert_eq!(
            log.len(),
            0,
            "a NULL model never notifies: {:?}",
            log.names()
        );

        // A model gets a new filter over the last key and notifies, even when it is the same.
        completion.set_model(Some(model.clone())).unwrap();
        assert_eq!(log.names(), ["model"]);
        assert_eq!(
            rows(),
            Some(COMPLETION_MATCHES),
            "rows matching the last key"
        );
        completion.set_model(Some(model.clone())).unwrap();
        assert_eq!(log.names(), ["model", "model"]);
        assert!(
            completion
                .get_model()
                .is_some_and(|current| current.same_model(&model))
        );
        assert_eq!(
            completion
                .compute_prefix(COMPLETION_KEY)
                .unwrap()
                .as_deref(),
            Some(COMPLETION_KEY),
            "apple and apricot share only the key"
        );
    });
}

#[test]
fn tool_item_group_set_label_always_replaces_the_label_widget() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let group = ToolItemGroup::new(Some(GROUP_LABEL), &environment).unwrap();
        let notify = NameLog::watch_widget(&group.widget());
        let changed = NameLog::default();
        let sink = changed.clone();
        group.connect_changed(move |name| sink.push(name));
        let first = group
            .get_label_widget()
            .expect("a text builds a label widget");

        group.set_label(Some(GROUP_LABEL)).unwrap();
        // GTK 3.24 (gtk-k10 palette probe): set_label_widget notifies label and label-widget
        // (frozen), then set_label notifies label again.
        let names = ["label", "label-widget", "label"];
        assert_eq!(notify.names(), names, "equal text too");
        assert_eq!(changed.names(), names);
        let second = group.get_label_widget().expect("a new label widget");
        assert!(
            !second.shares_object_with(&first),
            "a new GtkLabel each time"
        );
        assert!(second.widget_state().is_visible(), "the new label is shown");
        assert_eq!(group.get_label().as_deref(), Some(GROUP_LABEL));

        notify.clear();
        group.set_label(None).unwrap();
        assert_eq!(notify.names(), ["label", "label-widget", "label"]);
        assert!(group.get_label_widget().is_none());
        assert_eq!(group.get_label(), None);
        notify.clear();
        group.set_label(None).unwrap();
        assert_eq!(
            notify.names(),
            ["label"],
            "no label widget change, label still notifies"
        );
    });
}

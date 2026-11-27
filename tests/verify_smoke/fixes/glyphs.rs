//! Module: hex_toolkit.tests.verify_smoke.fixes.glyphs
//! Purpose: Regression tests for the glyphs group: a character the primary face lacks measures,
//! paints, wraps, ellipsizes and places cursors with the installed face covering it in Label,
//! Entry, TextView and text cells, characters the primary face has keep it, and the default
//! font map lists every installed family for the font chooser.
//! Created: 2026-11-17
//! Architecture: Nothing is bound, so text uses the default map and services. The missing
//! character is found at run time: the first sample scalar the label's primary font lacks and
//! some installed font covers with an outlined glyph, so no font name is assumed.

use crate::fixes::{Request, xdotool};
use crate::fixture::{NATIVE_TIMEOUT, on_scenario_stack, open_runtime_display, pump_until};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::entry::Entry;
use hex_toolkit::font::{
    FONT_NAME_ID_FAMILY, FONT_NAME_ID_TYPOGRAPHIC_FAMILY, Font, FontNameLanguage, GlyphId,
};
use hex_toolkit::font_chooser::{FontChooser, FontChooserLevel, FontFace, FontMap};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::system_fonts::{SystemFontIndex, default_font_map};
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::text_layout::{ShapedPieceLayout, ShapedTextLayout};
use hex_toolkit::text_run::ShapedTextRun;
use hex_toolkit::text_view::TextView;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget::{Label, LabelLayout};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{OffscreenWindow, Window};
use hex_toolkit::x11::X11FocusTime;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Scalars from blocks a Latin primary face rarely covers (CJK, kana, Hangul, symbols); the
/// tests use the first one the primary lacks and an installed face draws.
const SAMPLE_SCALARS: [char; 12] = [
    '\u{4e2d}',
    '\u{3042}',
    '\u{30a2}',
    '\u{d55c}',
    '\u{2318}',
    '\u{2603}',
    '\u{265e}',
    '\u{1d11e}',
    '\u{16a0}',
    '\u{0e01}',
    '\u{2b50}',
    '\u{1f600}',
];
/// A character every Latin primary face has.
const PRESENT: char = 'A';
/// English US names on the Windows platform, as the installed index reads them.
const WINDOWS_PLATFORM: u16 = 3;
const ENGLISH_US: u16 = 0x0409;
/// Hinting rounds advances and origins to whole pixels; ink edges are antialiased.
const ADVANCE_TOLERANCE: f64 = 1.0;
const PIXEL_TOLERANCE: f64 = 2.0;
const LAYOUT_EPSILON: f64 = 1e-6;
/// Repeats of the missing character in wrapped, ellipsized and cell text.
const REPEATS: usize = 12;
const NARROW_WIDTH: i32 = 40;
/// The click lands three quarters into the fallback glyph, so its trailing edge wins.
const CLICK_FRACTION: f64 = 0.75;
/// Generous bound on building, mapping and rendering a chooser.
const CHOOSER_TIME_LIMIT: Duration = Duration::from_secs(30);
/// The TreeView draws rows without a widget per row: every installed face (over 2000 here)
/// maps and renders in about 1.5 s in a debug build.
const DEFAULT_MAP_CHOOSER_LIMIT: Duration = Duration::from_secs(10);
const SANS_ALIAS: &str = "sans-serif";
/// The sans aliases the default map lists beside the chosen sans family.
const SANS_ALIASES: [&str; 3] = [SANS_ALIAS, "sans", "system-ui"];

/// The character the primary font lacks, the installed font covering it and its glyph there.
struct Missing {
    character: char,
    covering: Arc<Font>,
    glyph: GlyphId,
}

impl Missing {
    fn text(&self, count: usize) -> String {
        std::iter::repeat_n(self.character, count).collect()
    }

    fn len(&self) -> usize {
        self.character.len_utf8()
    }
}

/// An offscreen host with nothing bound: text resolves through the default services only.
fn unbound_host() -> OffscreenWindow {
    let host = OffscreenWindow::new().expect("offscreen window");
    assert!(host.widget().get_font_map().is_none());
    assert!(host.widget().get_label_render_services().is_none());
    host
}

fn map_in(host: &OffscreenWindow, child: &OwnedWidget) {
    host.set_child(Some(child)).expect("host takes child");
    child.widget_state().show().expect("child shows");
    host.render().expect("host renders");
    assert!(child.widget_state().get_mapped(), "child maps");
}

fn shaped(layout: LabelLayout) -> ShapedTextLayout {
    match layout {
        LabelLayout::Shaped(layout) => layout,
        LabelLayout::Itemized(_) => panic!("a plain label lays out shaped text"),
    }
}

/// A shown label of text mapped alone in an unbound host, with its shaped layout.
fn label_in_host(text: &str) -> (OffscreenWindow, Label, ShapedTextLayout) {
    let host = unbound_host();
    let label = Label::new(text);
    map_in(&host, &OwnedWidget::new(label.clone()));
    let layout = shaped(label.get_layout().expect("label layout"));
    assert!(label.take_render_error().is_none());
    (host, label, layout)
}

/// The font a default-services Label shapes with, which every other widget here shares.
fn primary_font() -> Arc<Font> {
    let (host, _, layout) = label_in_host(&PRESENT.to_string());
    let font = layout.lines()[0].run().font().clone();
    host.widget().destroy();
    font
}

fn has_outline(font: &Font, glyph: GlyphId) -> bool {
    font.glyph_outline(glyph)
        .unwrap()
        .control_bounds()
        .is_some()
}

/// The first sample scalar the primary lacks that an installed font draws, chosen through the
/// installed index the default services fall back to.
fn missing_character(primary: &Arc<Font>) -> Missing {
    for character in SAMPLE_SCALARS {
        if primary.glyph_for_char(character).unwrap().is_some() {
            continue;
        }
        let Some(covering) = SystemFontIndex::installed().covering_font(primary, character) else {
            continue;
        };
        assert!(!Arc::ptr_eq(&covering, primary));
        let glyph = covering
            .glyph_for_char(character)
            .unwrap()
            .expect("the covering font maps the character");
        if has_outline(&covering, glyph) {
            return Missing {
                character,
                covering,
                glyph,
            };
        }
    }
    panic!("no sample scalar is missing from the primary font and covered by an installed font")
}

/// Glyph indices of a run whose cluster starts at byte.
fn glyphs_at(run: &ShapedTextRun, byte: usize) -> Vec<usize> {
    (0..run.glyphs().len())
        .filter(|index| run.glyphs()[*index].source.byte_cluster == byte)
        .collect()
}

/// The logical advance a font gives one glyph at the run's size.
fn design_advance(font: &Font, glyph: GlyphId, run: &ShapedTextRun) -> f64 {
    let units = f64::from(font.glyph_metrics(glyph).unwrap().advance_width);
    units * run.options().font_size / f64::from(font.units_per_em())
}

/// Asserts the cluster at byte is one glyph of the covering font with its own advance.
fn assert_fallback_glyph(run: &ShapedTextRun, byte: usize, missing: &Missing) {
    let indices = glyphs_at(run, byte);
    assert_eq!(indices.len(), 1, "one glyph for the missing character");
    let index = indices[0];
    assert!(Arc::ptr_eq(run.glyph_font(index), &missing.covering));
    assert_eq!(
        run.glyphs()[index].source.glyph,
        missing.glyph,
        "not notdef"
    );
    let advance = run.glyph_advance(index).unwrap()[0];
    let expected = design_advance(&missing.covering, missing.glyph, run);
    assert!(advance > 0.0);
    assert!(
        (advance - expected).abs() <= ADVANCE_TOLERANCE,
        "fallback advance {advance} against the covering font's {expected}"
    );
    assert!(
        run.fallback_fonts()
            .iter()
            .any(|font| Arc::ptr_eq(font, &missing.covering))
    );
}

/// Asserts every glyph of a run is drawn by its primary font and none is notdef.
fn assert_primary_only(run: &ShapedTextRun) {
    assert!(run.fallback_fonts().is_empty());
    for index in 0..run.glyphs().len() {
        assert!(Arc::ptr_eq(run.glyph_font(index), run.font()));
        assert_ne!(run.glyphs()[index].source.glyph.value(), 0);
    }
}

/// The most common pixel, then the bounding box of every other pixel: [x0, y0, x1, y1].
fn ink_extent(surface: &CpuSurface) -> Option<[u32; 4]> {
    let size = surface.dimensions();
    let mut counts = std::collections::HashMap::new();
    for y in 0..size.height() {
        for x in 0..size.width() {
            let pixel = surface
                .pixel(x, y)
                .map(|p| [p.red, p.green, p.blue, p.alpha]);
            *counts.entry(pixel).or_insert(0usize) += 1;
        }
    }
    let background = counts.into_iter().max_by_key(|(_, count)| *count)?.0;
    let mut extent: Option<[u32; 4]> = None;
    for y in 0..size.height() {
        for x in 0..size.width() {
            if surface
                .pixel(x, y)
                .map(|p| [p.red, p.green, p.blue, p.alpha])
                == background
            {
                continue;
            }
            extent = Some(match extent {
                None => [x, y, x, y],
                Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
            });
        }
    }
    extent
}

fn english_family(font: &Font) -> String {
    let records = font.name_records().unwrap();
    [FONT_NAME_ID_TYPOGRAPHIC_FAMILY, FONT_NAME_ID_FAMILY]
        .into_iter()
        .find_map(|name_id| {
            records.iter().find_map(|record| {
                let english = record.platform == WINDOWS_PLATFORM
                    && record.language == FontNameLanguage::Platform(ENGLISH_US);
                (english && record.name_id == name_id)
                    .then(|| record.text.clone())
                    .flatten()
            })
        })
        .expect("an English family name")
}

#[test]
fn label_measures_and_paints_a_missing_character_with_the_covering_font() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let mixed = format!("{PRESENT}{}{PRESENT}", missing.character);
        let (host, label, layout) = label_in_host(&mixed);
        let run = layout.lines()[0].run();
        assert!(Arc::ptr_eq(run.font(), &primary), "the primary stays first");
        assert_fallback_glyph(run, PRESENT.len_utf8(), &missing);

        // The present characters keep the primary font's glyph and advance; a lone one is the
        // reference, as Pango never kerns across a font change.
        let (plain_host, plain, plain_layout) = label_in_host(&PRESENT.to_string());
        let plain_run = plain_layout.lines()[0].run();
        assert_primary_only(plain_run);
        let after = PRESENT.len_utf8() + missing.len();
        for byte in [0, after] {
            let [index] = glyphs_at(run, byte)[..] else {
                panic!("one glyph for {PRESENT}");
            };
            let [plain_index] = glyphs_at(plain_run, 0)[..] else {
                panic!("one glyph for {PRESENT}");
            };
            assert!(Arc::ptr_eq(run.glyph_font(index), &primary));
            assert_eq!(run.glyphs()[index].source, {
                let mut source = plain_run.glyphs()[plain_index].source;
                source.byte_cluster = byte;
                source
            });
            assert_eq!(
                run.glyph_advance(index),
                plain_run.glyph_advance(plain_index)
            );
        }

        // Measuring includes the fallback advance beside the second present glyph.
        let fallback = run
            .glyph_advance(glyphs_at(run, PRESENT.len_utf8())[0])
            .unwrap()[0];
        let present = plain_run.glyph_advance(0).unwrap()[0];
        let wide = Request::of(&label.widget()).width.natural;
        let narrow = Request::of(&plain.widget()).width.natural;
        assert!(
            (f64::from(wide - narrow) - (fallback + present)).abs() <= PIXEL_TOLERANCE,
            "request grows by {fallback} + {present}: {wide} - {narrow}"
        );
        assert!(layout.lines()[0].width() > plain_layout.lines()[0].width());
        plain_host.widget().destroy();
        host.widget().destroy();

        // The missing character alone paints the covering glyph's ink where the layout puts it.
        let (host, label, layout) = label_in_host(&missing.text(1));
        let run = layout.lines()[0].run();
        assert_fallback_glyph(run, 0, &missing);
        let ink = run
            .ink_bounds()
            .unwrap()
            .expect("the covering glyph has ink");
        let (x, y) = label.get_layout_offsets().unwrap();
        host.render().unwrap();
        assert!(label.take_render_error().is_none(), "the label paints");
        let pixels = host.get_pixbuf().unwrap().expect("a rendered surface");
        let [x0, y0, x1, y1] = ink_extent(pixels.surface()).expect("the label paints ink");
        let expected = [
            f64::from(x) + ink.minimum().x(),
            f64::from(y) + ink.minimum().y(),
            f64::from(x) + ink.maximum().x(),
            f64::from(y) + ink.maximum().y(),
        ];
        for (painted, expected) in [x0, y0, x1, y1].into_iter().zip(expected) {
            assert!(
                (f64::from(painted) - expected).abs() <= PIXEL_TOLERANCE,
                "painted ink {:?} against the covering glyph's {expected:?}",
                [x0, y0, x1, y1]
            );
        }
        host.widget().destroy();
    });
}

#[test]
fn wrapped_and_ellipsized_labels_keep_the_covering_font() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let text = missing.text(REPEATS);
        for wrap in [true, false] {
            let host = unbound_host();
            let label = Label::new(&text);
            if wrap {
                label.set_line_wrap(true).unwrap();
                label
                    .set_line_wrap_mode(hex_toolkit::widget::LabelWrapMode::Character)
                    .unwrap();
            } else {
                label
                    .set_ellipsize(hex_toolkit::text_layout::TextEllipsizeMode::End)
                    .unwrap();
            }
            label.widget().set_size_request(NARROW_WIDTH, -1).unwrap();
            map_in(&host, &OwnedWidget::new(label.clone()));
            let layout = shaped(label.get_layout().unwrap());
            assert!(label.take_render_error().is_none(), "wrap {wrap}");
            let lines = layout.lines();
            if wrap {
                assert!(lines.len() > 1, "the narrow label wraps");
            } else {
                assert_eq!(lines.len(), 1);
                assert!(lines[0].ellipsis().is_some(), "the narrow label ellipsizes");
            }
            for line in lines {
                let run = line.run();
                assert_fallback_glyph(run, 0, &missing);
                for index in 0..run.glyphs().len() {
                    assert_ne!(run.glyphs()[index].source.glyph.value(), 0, "wrap {wrap}");
                }
            }
            host.widget().destroy();
        }
    });
}

fn strong_x(layout: &ShapedPieceLayout, byte: usize) -> f64 {
    layout.line_cursor_positions(byte).unwrap().strong_x
}

#[test]
fn entry_cursor_positions_cross_the_fallback_boundary() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let text = format!("{PRESENT}{}{PRESENT}", missing.character);
        let host = unbound_host();
        let entry = Entry::new(&text).unwrap();
        let plain = Entry::new(&PRESENT.to_string()).unwrap();
        let column = hex_toolkit::widget_box::WidgetBox::new(
            hex_toolkit::box_layout::BoxOrientation::Vertical,
            0,
        );
        for child in [&entry, &plain] {
            child.widget().show().unwrap();
            column
                .pack_start(OwnedWidget::new(child.clone()), false, false, 0)
                .unwrap();
        }
        map_in(&host, &OwnedWidget::new(column));
        let layout = entry.get_layout().unwrap();
        let plain_layout = plain.get_layout().unwrap();
        assert_eq!(layout.pieces().len(), 1, "fallback stays inside one piece");
        let run = layout.pieces()[0].layout().lines()[0].run();
        assert_fallback_glyph(run, PRESENT.len_utf8(), &missing);
        let fallback = run
            .glyph_advance(glyphs_at(run, PRESENT.len_utf8())[0])
            .unwrap()[0];
        let present = strong_x(&plain_layout, PRESENT.len_utf8());

        // Each boundary sits after the glyphs before it; the present characters keep their width.
        let after = PRESENT.len_utf8() + missing.len();
        let close = |actual: f64, expected: f64, what: &str| {
            assert!(
                (actual - expected).abs() < LAYOUT_EPSILON,
                "{what}: {actual} vs {expected}"
            );
        };
        close(strong_x(&layout, 0), 0.0, "start");
        close(
            strong_x(&layout, PRESENT.len_utf8()),
            present,
            "before the fallback glyph",
        );
        close(
            strong_x(&layout, after),
            present + fallback,
            "after the fallback glyph",
        );
        close(strong_x(&layout, text.len()), layout.width(), "end");
        close(
            layout.width() - (present + fallback),
            present,
            "trailing present glyph",
        );
        assert!(
            layout
                .line_cursor_positions(PRESENT.len_utf8() + 1)
                .is_err(),
            "inside"
        );

        // The line box grows to the covering font's extents, as Pango unites run extents.
        assert!(layout.height() >= plain_layout.height());
        let height = layout.line_cursor_positions(after).unwrap().height;
        close(height, layout.height(), "cursor spans the line box");

        // Painting with the fallback glyph succeeds.
        host.render().unwrap();
        assert!(entry.take_render_error().is_none(), "the entry paints");
        host.widget().destroy();
    });
}

#[test]
fn click_on_the_fallback_glyph_places_the_cursor_after_it() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let text = format!("{PRESENT}{}{PRESENT}", missing.character);
        let (runtime, _init) = open_runtime_display("verify_smoke_fix_glyphs");
        let context = runtime.context();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        let entry = Entry::new(&text).unwrap();
        entry.widget().show().unwrap();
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
        entry.editable().set_position(Some(0));
        // GTK positions count characters: the one before, then the missing one.
        let position = 2;

        let layout = entry.get_layout().unwrap();
        let before = strong_x(&layout, PRESENT.len_utf8());
        let after_byte = PRESENT.len_utf8() + missing.len();
        let after = strong_x(&layout, after_byte);
        let (x_offset, y_offset) = entry.get_layout_offsets().unwrap();
        let allocation = entry.widget().allocation();
        let x = f64::from(x_offset - allocation.x) + before + (after - before) * CLICK_FRACTION;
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
                entry.widget().has_focus() && entry.editable().get_position() == position
            }),
            "the click at ({x}, {y}) puts the cursor after the fallback glyph, not at {}: {:?}",
            entry.editable().get_position(),
            entry.take_render_error()
        );
        window.widget().destroy();
    });
}

#[test]
fn text_view_and_cells_shape_the_missing_character_with_the_covering_font() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let text = format!("{PRESENT}{}", missing.text(REPEATS));

        // TextView: the span holding the missing characters shapes them with the covering font,
        // the one holding the present character with the primary font.
        let host = unbound_host();
        let view = TextView::new().unwrap();
        view.get_buffer().set_text(&text).unwrap();
        map_in(&host, &OwnedWidget::new(view.clone()));
        let styled = view.styled_layout(f64::from(i16::MAX)).unwrap();
        let runs: Vec<&ShapedTextRun> = styled
            .spans
            .iter()
            .flat_map(|span| span.layout.lines().iter().map(|line| line.run()))
            .collect();
        let fallback_runs = runs
            .iter()
            .filter(|run| run.text().starts_with(missing.character))
            .inspect(|run| assert_fallback_glyph(run, 0, &missing))
            .count();
        assert!(fallback_runs > 0, "a span holds the missing characters");
        let present = runs
            .iter()
            .find(|run| run.text().starts_with(PRESENT))
            .expect("a span holds the present character");
        let first = glyphs_at(present, 0)[0];
        assert!(Arc::ptr_eq(present.glyph_font(first), &primary));
        host.widget().destroy();

        // A plain text cell measures the fallback glyphs as the label does.
        let cell_width = |text: &str| {
            let host = unbound_host();
            let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
            let iter = store.append().unwrap();
            store
                .set_value(&iter, 0, ColumnValue::String(Some(text.to_owned())))
                .unwrap();
            let tree = TreeView::new().unwrap();
            tree.set_model(Some(store.model())).unwrap();
            let renderer = CellRendererText::new();
            let column =
                TreeViewColumn::new_with_attributes("", &renderer.renderer(), &[("text", 0)])
                    .unwrap();
            tree.append_column(&column).unwrap();
            map_in(&host, &OwnedWidget::new(tree.clone()));
            let width = Request::of(&tree.widget()).width.natural;
            host.widget().destroy();
            width
        };
        let label_width = |text: &str| {
            let (host, _, layout) = label_in_host(text);
            let width = layout.lines()[0].width();
            host.widget().destroy();
            width
        };
        let present = PRESENT.to_string();
        let cell_growth = f64::from(cell_width(&text) - cell_width(&present));
        let label_growth = label_width(&text) - label_width(&present);
        assert!(
            (cell_growth - label_growth).abs() <= PIXEL_TOLERANCE,
            "cell grows {cell_growth} for the fallback glyphs, the label {label_growth}"
        );
    });
}

#[test]
fn default_font_map_lists_every_installed_family() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let map = default_font_map();
        let families: Vec<String> = map
            .list_families()
            .iter()
            .map(|family| family.name().to_owned())
            .collect();
        let mut unique = families.clone();
        unique.sort_by_key(|name| name.to_ascii_lowercase());
        unique.dedup_by_key(|name| name.to_ascii_lowercase());
        assert_eq!(unique.len(), families.len(), "each family once");
        let listed = |name: &str| {
            families
                .iter()
                .any(|family| family.eq_ignore_ascii_case(name))
        };
        let primary_family = english_family(&primary);
        let covering_family = english_family(&missing.covering);
        assert!(listed(&primary_family), "{primary_family} is listed");
        assert!(listed(SANS_ALIAS), "the sans alias is listed");
        assert!(
            listed(&covering_family),
            "{covering_family} is listed beside sans"
        );
        assert!(families.len() > 2, "every installed family, not only sans");
        let face = map
            .resolve(&TextFontDescription {
                family: Some(covering_family.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(face.family().name(), covering_family);
        assert!(
            face.font()
                .glyph_for_char(missing.character)
                .unwrap()
                .is_some()
        );

        // The map an unbound widget falls back to is this one.
        let host = unbound_host();
        let effective = host.widget().effective_font_map().unwrap().unwrap();
        assert!(effective.same_map(&map));
        assert_eq!(effective.list_families().len(), families.len());
        host.widget().destroy();
    });
}

/// The default map's faces of the primary family, its sans aliases (the CSS initial family must
/// resolve) and the covering family, whose faces still load on demand.
fn two_family_map(primary: &Arc<Font>, missing: &Missing) -> (FontMap, [String; 2]) {
    let names = [english_family(primary), english_family(&missing.covering)];
    let faces: Vec<FontFace> = default_font_map()
        .faces()
        .iter()
        .filter(|face| {
            let family = face.family().name();
            names.iter().any(|name| family == name) || SANS_ALIASES.contains(&family)
        })
        .cloned()
        .collect();
    (FontMap::new(faces), names)
}

#[test]
fn font_chooser_lists_and_selects_installed_families() {
    on_scenario_stack(|| {
        let primary = primary_font();
        let missing = missing_character(&primary);
        let (map, [primary_family, covering_family]) = two_family_map(&primary, &missing);
        let started = Instant::now();
        let chooser = FontChooser::new(map.clone()).unwrap();
        assert_eq!(chooser.visible_faces().len(), map.faces().len());
        chooser.set_level(FontChooserLevel::FAMILY).unwrap();
        let rows: Vec<String> = chooser
            .visible_faces()
            .iter()
            .map(|face| face.family().name().to_owned())
            .collect();
        assert_eq!(
            rows.len(),
            2 + SANS_ALIASES.len(),
            "one row per family: {rows:?}"
        );
        assert!(rows.contains(&primary_family) && rows.contains(&covering_family));
        let wanted = covering_family.clone();
        chooser
            .set_filter_func(Some(std::rc::Rc::new(move |family, _| {
                family.name().eq_ignore_ascii_case(&wanted)
            })))
            .unwrap();
        assert_eq!(chooser.visible_faces().len(), 1);
        chooser.set_filter_func(None).unwrap();
        chooser
            .set_font_desc(&TextFontDescription {
                family: Some(covering_family.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            chooser.font_desc().family.as_deref(),
            Some(covering_family.as_str())
        );

        // One render maps the chooser with the covering face selected and its row drawn.
        let host = unbound_host();
        map_in(&host, &OwnedWidget::new(chooser.clone()));
        assert!(chooser.take_source_error().is_none());
        assert!(chooser.font_list().take_measurement_error().is_none());
        let elapsed = started.elapsed();
        assert!(elapsed < CHOOSER_TIME_LIMIT, "the chooser took {elapsed:?}");
        host.widget().destroy();
    });
}

/// A mapped FontChooser renders again offscreen (its TreeView reallocates windowless).
#[test]
fn font_chooser_renders_twice() {
    on_scenario_stack(|| {
        let host = unbound_host();
        crate::fixture::bind_text_services(&host.widget());
        let chooser = FontChooser::new(crate::fixture::fixture_font_map()).unwrap();
        map_in(&host, &OwnedWidget::new(chooser.clone()));
        host.render().expect("a second render");
        host.widget().destroy();
    });
}

#[test]
fn font_chooser_over_the_default_map_maps_quickly() {
    on_scenario_stack(|| {
        let map = default_font_map();
        let started = Instant::now();
        let host = unbound_host();
        let chooser = FontChooser::new(map.clone()).unwrap();
        map_in(&host, &OwnedWidget::new(chooser.clone()));
        assert_eq!(chooser.visible_faces().len(), map.faces().len());
        chooser.set_level(FontChooserLevel::FAMILY).unwrap();
        assert_eq!(chooser.visible_faces().len(), map.list_families().len());
        host.render().unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed < DEFAULT_MAP_CHOOSER_LIMIT,
            "the chooser took {elapsed:?}"
        );
        host.widget().destroy();
    });
}

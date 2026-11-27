//! Module: hex_toolkit.tests.verify_deep.gaps.text
//! Purpose: Verify Entry bidi itemization across attribute and preedit pieces (Pango cursor and
//! selection geometry, visual arrow movement in pixel order), colour emoji glyphs (installed
//! CBDT pixels, synthetic CBDT, sbix and COLR tables), fontconfig configuration parsing and its
//! substitution, and XSETTINGS read, change and notify under Xvfb.
//! Created: 2026-11-18
//! Architecture: Entries lay out offscreen with the fixture face (DejaVu Sans has Hebrew), or with
//! the installed default map for emoji. Synthetic fonts and fontconfig files are built by the
//! test under the verification work folder. XSETTINGS tests own the selection from a second X
//! connection (the crate's X11Connection) and watch GtkSettings notify through gtk_init.

use crate::fixture::{OffscreenHost, on_scenario_stack};
use hex_toolkit::entry::{Entry, EntryMovementStep};
use hex_toolkit::font::{ColorGlyph, Font, GlyphId};
use hex_toolkit::fontconfig::{FontBinding, FontConfig, FontPattern};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::im_context::{ImContext, ImContextClass, ImError, ImPreedit};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextFontDescription, TextFontDescriptionValue, TextTagStyle,
    TextTagValue,
};
use hex_toolkit::text_layout::ShapedPieceLayout;
use hex_toolkit::text_run::TextShapeDirection;
use hex_toolkit::widget::{LabelAttribute, LabelAttributes};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// "abc " Latin, three Hebrew letters (two bytes each), then " def".
const MIXED_TEXT: &str = "abc \u{05D0}\u{05D1}\u{05D2} def";
const HEBREW_START: usize = 4;
const HEBREW_END: usize = 10;
const HEBREW_LETTER_BYTES: usize = 2;
/// A right-to-left paragraph: a Hebrew word, a space, then Latin at level 2.
const RTL_TEXT: &str = "\u{05E9}\u{05DC}\u{05D5}\u{05DD} abc";
const RTL_LATIN_START: usize = 9;
const WIDE_CHARS: i32 = 40;
const LAYOUT_EPSILON: f64 = 1e-6;
const LARGE_POINTS: i32 = 24;
const EMOJI: char = '\u{1F600}';
/// Pixels whose channels spread this far apart count as coloured, not grey text.
const COLOR_SPREAD: u8 = 60;
const COLOR_PIXELS_MINIMUM: usize = 10;
/// The verification work folder the synthetic configuration files go under.
const WORK_FOLDER: &str = "/home/x/.cache/hextk-verify/work-gap-text";

fn hebrew_byte(letter: usize) -> usize {
    HEBREW_START + letter * HEBREW_LETTER_BYTES
}

/// A shown Entry with fixture fonts in a fresh offscreen host.
fn mapped_entry(text: &str) -> (OffscreenHost, OwnedWidget, Entry) {
    let host = OffscreenHost::new();
    let entry = Entry::new(text).unwrap();
    entry.set_width_chars(WIDE_CHARS);
    let owned = OwnedWidget::new(entry.clone());
    host.map(&owned);
    (host, owned, entry)
}

fn layout_of(entry: &Entry) -> ShapedPieceLayout {
    entry
        .get_layout()
        .unwrap_or_else(|error| panic!("{error:?}: {:?}", entry.take_render_error()))
}

fn piece_summary(layout: &ShapedPieceLayout) -> Vec<(std::ops::Range<usize>, u8)> {
    layout
        .pieces()
        .iter()
        .map(|piece| (piece.bytes(), piece.level()))
        .collect()
}

fn piece_left(layout: &ShapedPieceLayout, index: usize) -> f64 {
    let ranges = layout
        .line_x_ranges(layout.pieces()[index].bytes())
        .unwrap();
    ranges[0][0]
}

fn piece_right(layout: &ShapedPieceLayout, index: usize) -> f64 {
    let ranges = layout
        .line_x_ranges(layout.pieces()[index].bytes())
        .unwrap();
    ranges[ranges.len() - 1][1]
}

fn cursor(layout: &ShapedPieceLayout, byte: usize) -> (f64, f64) {
    let geometry = layout.line_cursor_positions(byte).unwrap();
    (geometry.strong_x, geometry.weak_x)
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < LAYOUT_EPSILON,
        "{what}: {actual} against {expected}"
    );
}

#[test]
fn mixed_direction_entry_itemizes_bidi_runs_in_visual_order() {
    on_scenario_stack(|| {
        let (host, owned, entry) = mapped_entry(MIXED_TEXT);
        let layout = layout_of(&entry);
        assert_eq!(
            piece_summary(&layout),
            vec![
                (0..HEBREW_START, 0),
                (HEBREW_START..HEBREW_END, 1),
                (HEBREW_END..MIXED_TEXT.len(), 0)
            ],
            "Pango cuts the line where the bidi level changes"
        );
        assert_eq!(layout.direction(), TextShapeDirection::LeftToRight);
        assert_eq!(
            layout.pieces()[1].direction(),
            TextShapeDirection::RightToLeft
        );
        assert_eq!(layout.visual_order(), vec![0, 1, 2]);
        let (latin, hebrew) = (piece_right(&layout, 0), piece_right(&layout, 1));
        assert_close(piece_left(&layout, 1), latin, "the Hebrew run follows abc");
        assert_close(piece_left(&layout, 2), hebrew, "def follows the Hebrew run");

        // The first Hebrew letter is the rightmost: right-to-left inside its run.
        let letters: Vec<f64> = (0..=3)
            .map(|letter| cursor(&layout, hebrew_byte(letter)).0)
            .collect();
        assert!(letters[1] < hebrew && letters[1] > latin, "inside the run");
        assert!(letters[2] < letters[1], "later letters lie further left");

        // pango_layout_get_cursor_pos at the run edges: the strong cursor sits where text of
        // the paragraph direction goes, the weak one where right-to-left text goes.
        let (strong, weak) = cursor(&layout, HEBREW_START);
        assert_close(strong, latin, "strong cursor after the space");
        assert_close(weak, hebrew, "weak cursor at the Hebrew run's leading edge");
        let (strong, weak) = cursor(&layout, HEBREW_END);
        assert_close(
            strong,
            hebrew,
            "strong cursor before the space after the run",
        );
        assert_close(
            weak,
            latin,
            "weak cursor at the last letter's trailing edge",
        );
        let (strong, weak) = cursor(&layout, hebrew_byte(1));
        assert_close(strong, weak, "inside one run both cursors agree");
        assert_close(strong, letters[1], "between the first two letters");
        let (strong, weak) = cursor(&layout, MIXED_TEXT.len());
        assert_close(strong, layout.width(), "the end cursor is at the line end");
        assert_close(weak, strong, "the end follows Latin text");
        assert!(entry.take_render_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn right_to_left_paragraph_places_embedded_latin_left_of_the_hebrew() {
    on_scenario_stack(|| {
        let (host, owned, entry) = mapped_entry(RTL_TEXT);
        let layout = layout_of(&entry);
        assert_eq!(layout.direction(), TextShapeDirection::RightToLeft);
        assert_eq!(
            piece_summary(&layout),
            vec![
                (0..RTL_LATIN_START, 1),
                (RTL_LATIN_START..RTL_TEXT.len(), 2)
            ],
            "Latin inside a right-to-left paragraph takes level 2"
        );
        assert_eq!(layout.visual_order(), vec![1, 0], "L2 puts abc on the left");
        assert_close(piece_left(&layout, 1), 0.0, "abc starts the line");
        assert_close(
            piece_left(&layout, 0),
            piece_right(&layout, 1),
            "the Hebrew run follows abc to its right",
        );
        // At the start the strong cursor is the paragraph's right edge.
        let (strong, _) = cursor(&layout, 0);
        assert_close(
            strong,
            layout.width(),
            "the start of an RTL line is its right edge",
        );
        // At the end the previous character is Latin, against the paragraph direction: the
        // strong cursor is the line's end (left edge), the weak one after the c.
        let (strong, weak) = cursor(&layout, RTL_TEXT.len());
        assert_close(strong, 0.0, "strong cursor at the RTL line end");
        assert_close(weak, piece_right(&layout, 1), "weak cursor after abc");
        assert!(entry.take_render_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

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

#[test]
fn attribute_pieces_split_inside_a_right_to_left_run_and_reorder() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let entry = Entry::new(MIXED_TEXT).unwrap();
        entry.set_width_chars(WIDE_CHARS);
        let split = hebrew_byte(1);
        let attributes = LabelAttributes::new(&[LabelAttribute {
            start_byte: split,
            end_byte: usize::MAX,
            style: large_style(),
        }]);
        entry.set_attributes(Some(&attributes)).unwrap();
        let owned = OwnedWidget::new(entry.clone());
        host.map(&owned);
        let layout = layout_of(&entry);
        assert_eq!(
            piece_summary(&layout),
            vec![
                (0..HEBREW_START, 0),
                (HEBREW_START..split, 1),
                (split..HEBREW_END, 1),
                (HEBREW_END..MIXED_TEXT.len(), 0)
            ],
            "attribute and bidi edges both cut pieces"
        );
        assert!(
            layout.pieces()[2].layout().options().font_size
                > layout.pieces()[1].layout().options().font_size
        );
        assert_eq!(
            layout.visual_order(),
            vec![0, 2, 1, 3],
            "the right-to-left pieces swap: the large letters lie left of the first"
        );
        assert_close(
            piece_left(&layout, 1),
            piece_right(&layout, 2),
            "the small first letter is the run's rightmost piece",
        );
        // The cursor between the two right-to-left pieces is one point in both.
        let (strong, weak) = cursor(&layout, split);
        assert_close(strong, piece_left(&layout, 1), "between the RTL pieces");
        assert_close(weak, strong, "one edge inside the run");
        // A selection over b..second letter gives two disjoint ranges in visual order.
        let ranges = layout.line_x_ranges(1..split).unwrap();
        assert_eq!(ranges.len(), 2, "{ranges:?}");
        assert_close(
            ranges[0][1],
            piece_right(&layout, 0),
            "bc and the space end the Latin",
        );
        assert_close(
            ranges[1][0],
            piece_left(&layout, 1),
            "the first letter's left edge",
        );
        assert_close(
            ranges[1][1],
            piece_right(&layout, 1),
            "the first letter's right edge",
        );
        assert!(entry.take_render_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

/// The selection CSS makes selected text differ from the unselected render.
const SELECTION_CSS: &str = "selection { background-color: #ff0000; color: #00ff00; }";

fn surface_of(host: &OffscreenWindow, entry: &Entry) -> CpuSurface {
    host.render().unwrap();
    assert!(entry.take_render_error().is_none(), "the entry draws");
    host.get_pixbuf()
        .unwrap()
        .expect("a rendered surface")
        .surface()
        .clone()
}

/// Columns whose pixel in the row changed between two renders.
fn changed_columns(before: &CpuSurface, after: &CpuSurface, row: u32) -> Vec<u32> {
    (0..after.dimensions().width())
        .filter(|column| before.pixel(*column, row) != after.pixel(*column, row))
        .collect()
}

#[test]
fn selection_across_a_run_boundary_paints_disjoint_visual_rectangles() {
    on_scenario_stack(|| {
        use hex_toolkit::css::CssStylesheet;
        use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
        let host = OffscreenWindow::new().unwrap();
        crate::fixture::bind_text_services(&host.widget());
        let entry = Entry::new(MIXED_TEXT).unwrap();
        entry.set_width_chars(WIDE_CHARS);
        entry.widget().show().unwrap();
        host.set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        host.render().unwrap();
        let sheet =
            CssStylesheet::parse(SELECTION_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        let style = entry.widget().get_style_context().unwrap();
        let _provider = style.add_provider(Arc::new(sheet));
        entry.editable().set_editable(false);
        let layout = layout_of(&entry);
        let (x_offset, y_offset) = entry.get_layout_offsets().unwrap();
        // Logical b..first Hebrew letter: "bc " on the left and the rightmost letter alone.
        let before = surface_of(&host, &entry);
        entry.editable().select_region(1, Some(5));
        let surface = surface_of(&host, &entry);
        let row = (f64::from(y_offset) + layout.line_metrics().ascent / 2.0) as u32;
        let red = changed_columns(&before, &surface, row);
        assert!(!red.is_empty(), "the selection paints");
        let at = |x: f64| (f64::from(x_offset) + x).round() as u32;
        let (b_start, latin_end) = (cursor(&layout, 1).0, piece_right(&layout, 0));
        let (letter_left, hebrew_right) =
            (cursor(&layout, hebrew_byte(1)).0, piece_right(&layout, 1));
        assert!(
            red.iter()
                .all(|x| *x + 1 >= at(b_start) && *x <= at(hebrew_right) + 1),
            "selected pixels stay between b and the Hebrew run's right edge: {red:?}"
        );
        let middle_gap = at((latin_end + letter_left) / 2.0);
        assert!(
            !red.contains(&middle_gap),
            "the unselected second and third letters between the ranges stay unselected"
        );
        assert!(
            red.contains(&at((b_start + latin_end) / 2.0)),
            "bc is selected"
        );
        assert!(
            red.contains(&at((letter_left + hebrew_right) / 2.0)),
            "the first Hebrew letter, drawn rightmost, is selected"
        );
        host.widget().destroy();
    });
}

#[test]
fn arrow_keys_walk_mixed_text_in_pixel_order() {
    on_scenario_stack(|| {
        let (host, owned, entry) = mapped_entry(MIXED_TEXT);
        let layout = layout_of(&entry);
        let byte_of = |position: usize| {
            MIXED_TEXT
                .char_indices()
                .map(|(byte, _)| byte)
                .chain(std::iter::once(MIXED_TEXT.len()))
                .nth(position)
                .unwrap()
        };
        let positions = MIXED_TEXT.chars().count();
        entry.editable().set_position(Some(0));
        let mut visited = vec![0];
        let mut previous = cursor(&layout, 0).0;
        for _ in 0..positions {
            entry
                .move_cursor_action(
                    EntryMovementStep::VisualPositions,
                    1,
                    false,
                    WidgetLayoutDirection::LeftToRight,
                )
                .unwrap();
            let position = entry.editable().get_position();
            let x = cursor(&layout, byte_of(position)).0;
            assert!(
                x > previous + LAYOUT_EPSILON,
                "Right moves the strong cursor right: {x} after {previous} at {position}, \
                 visited {visited:?}"
            );
            previous = x;
            visited.push(position);
        }
        let mut sorted = visited.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            sorted.len(),
            positions + 1,
            "every position once: {visited:?}"
        );
        assert_eq!(
            *visited.last().unwrap(),
            positions,
            "the walk ends at the line end"
        );
        // Inside the right-to-left run Right goes to the logically earlier letter.
        let into_run = visited.iter().position(|position| *position == 4).unwrap();
        assert_eq!(
            &visited[into_run..into_run + 4],
            &[4, 6, 5, 7][..],
            "Right crosses the Hebrew letters from the third (leftmost) to the first"
        );
        for _ in 0..positions {
            entry
                .move_cursor_action(
                    EntryMovementStep::VisualPositions,
                    -1,
                    false,
                    WidgetLayoutDirection::LeftToRight,
                )
                .unwrap();
            let x = cursor(&layout, byte_of(entry.editable().get_position())).0;
            assert!(
                x < previous - LAYOUT_EPSILON,
                "Left moves the strong cursor left"
            );
            previous = x;
        }
        assert_eq!(entry.editable().get_position(), 0);
        assert!(entry.take_render_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

/// An input method whose preedit is fixed right-to-left text.
struct HebrewPreedit;

impl ImContextClass for HebrewPreedit {
    fn get_preedit_string(&self, _context: &ImContext) -> Result<ImPreedit, ImError> {
        Ok(ImPreedit {
            text: "\u{05D0}\u{05D1}".to_owned(),
            cursor_characters: 2,
            attributes: Vec::new(),
        })
    }
}

#[test]
fn a_right_to_left_preedit_is_itemized_with_the_entry_text() {
    on_scenario_stack(|| {
        let (host, owned, entry) = mapped_entry("abc def");
        entry.editable().set_position(Some(4));
        let context = ImContext::with_class(Rc::new(HebrewPreedit));
        entry.set_input_method(&context).unwrap();
        context.emit_preedit_changed().unwrap();
        assert_eq!(entry.preedit().text, "\u{05D0}\u{05D1}");
        let layout = layout_of(&entry);
        assert_eq!(layout.text(), "abc \u{05D0}\u{05D1}def");
        let preedit = 4..8;
        assert_eq!(
            piece_summary(&layout),
            vec![(0..4, 0), (preedit.clone(), 1), (8..layout.text().len(), 0)],
            "the preedit is one right-to-left piece of the paragraph"
        );
        let first_letter = cursor(&layout, 6).0;
        assert!(
            first_letter > piece_left(&layout, 1) && first_letter < piece_right(&layout, 1),
            "inside the preedit run"
        );
        assert!(
            cursor(&layout, 4).1 > first_letter,
            "the preedit's first letter draws on its right"
        );
        assert!(entry.take_render_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

// ---- colour emoji ----

fn color_pixels(surface: &CpuSurface) -> Vec<RgbaPixel> {
    let size = surface.dimensions();
    let mut found = Vec::new();
    for y in 0..size.height() {
        for x in 0..size.width() {
            let pixel = surface.pixel(x, y).unwrap();
            let channels = [pixel.red, pixel.green, pixel.blue];
            let spread = channels.iter().max().unwrap() - channels.iter().min().unwrap();
            if spread >= COLOR_SPREAD {
                found.push(pixel);
            }
        }
    }
    found
}

/// The first installed face with colour glyph tables that covers the emoji, if any.
fn installed_color_font() -> Option<PathBuf> {
    let output = std::process::Command::new("fc-list")
        .args([":charset=1f600", "file"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split(':').next())
        .map(PathBuf::from)
        .find(|path| {
            std::fs::read(path)
                .ok()
                .and_then(|bytes| Font::from_bytes_at_index(bytes.into(), 0).ok())
                .is_some_and(|font| {
                    let formats = font.color_formats();
                    formats.cbdt || formats.sbix || formats.colr
                })
        })
}

#[test]
fn an_installed_color_emoji_draws_colored_pixels_scaled_to_the_font_size() {
    on_scenario_stack(|| {
        let Some(path) = installed_color_font() else {
            eprintln!(
                "no colour emoji font installed: the synthetic table tests cover the parsers"
            );
            return;
        };
        let font = Font::from_bytes_at_index(std::fs::read(&path).unwrap().into(), 0).unwrap();
        let glyph = font
            .glyph_for_char(EMOJI)
            .unwrap()
            .expect("the emoji is covered");
        let Some(ColorGlyph::Bitmap(bitmap)) = font.color_glyph(glyph, 16.0).unwrap() else {
            panic!("a bitmap emoji font gives a bitmap");
        };
        assert!(bitmap.dimensions.width() > 0 && bitmap.pixels_per_em > 0);
        assert!(
            bitmap
                .pixels
                .iter()
                .any(|pixel| { pixel.alpha > 0 && pixel.red.abs_diff(pixel.blue) >= COLOR_SPREAD }),
            "the decoded emoji is coloured"
        );

        // An unbound Entry uses the installed fonts: the emoji comes from the colour font with
        // its own advance (not notdef), and paints coloured pixels.
        let host = OffscreenWindow::new().unwrap();
        let text = format!("a{EMOJI}b");
        let entry = Entry::new(&text).unwrap();
        entry.widget().show().unwrap();
        host.set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        host.render().unwrap();
        let layout = layout_of(&entry);
        let run = layout.pieces()[0].layout().lines()[0].run();
        let index = run
            .glyphs()
            .iter()
            .position(|glyph| glyph.source.byte_cluster == 1)
            .expect("the emoji glyph");
        assert_ne!(run.glyphs()[index].source.glyph.value(), 0, "not notdef");
        let emoji_font = run.glyph_font(index);
        assert!(
            emoji_font.color_formats() != Default::default(),
            "a colour font draws it"
        );
        let size = run.options().font_size;
        let advance = run.glyph_advance(index).unwrap()[0];
        let design = emoji_font
            .glyph_metrics(run.glyphs()[index].source.glyph)
            .unwrap()
            .advance_width;
        let expected = f64::from(design) * size / f64::from(emoji_font.units_per_em());
        assert!(
            (advance - expected).abs() < 0.5,
            "the emoji measures its own advance: {advance} against {expected}"
        );
        let black = hex_toolkit::color::ProfiledColor::new(
            [0.0; 3],
            1.0,
            hex_toolkit::color::RgbProfile::Srgb,
        )
        .unwrap();
        let fills = layout
            .vector_fills(hex_toolkit::vector_path::FlattenOptions::default(), black)
            .unwrap();
        let colored_fills = fills.iter().filter(|fill| fill.color != black).count();
        assert!(
            colored_fills >= COLOR_PIXELS_MINIMUM,
            "the emoji fills carry the bitmap's colours: {colored_fills} of {}",
            fills.len()
        );
        let surface = surface_of(&host, &entry);
        let colored = color_pixels(&surface);
        assert!(
            colored.len() >= COLOR_PIXELS_MINIMUM,
            "coloured emoji pixels: {}",
            colored.len()
        );
        let ink: Vec<u32> = {
            let mut columns = Vec::new();
            for y in 0..surface.dimensions().height() {
                for x in 0..surface.dimensions().width() {
                    let pixel = surface.pixel(x, y).unwrap();
                    let channels = [pixel.red, pixel.green, pixel.blue];
                    if channels.iter().max().unwrap() - channels.iter().min().unwrap()
                        >= COLOR_SPREAD
                    {
                        columns.push(x);
                    }
                }
            }
            columns
        };
        let span = ink.iter().max().unwrap() - ink.iter().min().unwrap() + 1;
        assert!(
            f64::from(span) <= size * 1.5 && f64::from(span) >= size * 0.5,
            "the bitmap is scaled to the font size: {span} px at {size}"
        );
        assert!(entry.take_render_error().is_none());
        host.widget().destroy();
    });
}

// A minimal static sfnt for the colour table parsers: head, hhea, maxp, hmtx, cmap (format 12
// mapping one emoji to glyph 1) plus the given tables, sorted and four-byte aligned.
const SYNTHETIC_UNITS: u16 = 1000;
const SYNTHETIC_GLYPHS: u16 = 4;
const SYNTHETIC_PPEM: u8 = 20;

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

fn be32(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

fn sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&be32(0x0001_0000));
    head[12..16].copy_from_slice(&be32(0x5f0f_3cf5));
    head[18..20].copy_from_slice(&be16(SYNTHETIC_UNITS));
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&be32(0x0001_0000));
    hhea[4..6].copy_from_slice(&be16(800));
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&be16(SYNTHETIC_GLYPHS));
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&be32(0x0001_0000));
    maxp[4..6].copy_from_slice(&be16(SYNTHETIC_GLYPHS));
    let mut hmtx = Vec::new();
    for _ in 0..SYNTHETIC_GLYPHS {
        hmtx.extend(be16(SYNTHETIC_UNITS));
        hmtx.extend(be16(0));
    }
    let mut cmap = Vec::new();
    cmap.extend(be16(0));
    cmap.extend(be16(1));
    cmap.extend(be16(3));
    cmap.extend(be16(10));
    cmap.extend(be32(12));
    cmap.extend(be16(12));
    cmap.extend(be16(0));
    cmap.extend(be32(28));
    cmap.extend(be32(0));
    cmap.extend(be32(1));
    cmap.extend(be32(EMOJI as u32));
    cmap.extend(be32(EMOJI as u32));
    cmap.extend(be32(1));
    tables.extend([
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"maxp", maxp),
        (*b"hmtx", hmtx),
        (*b"cmap", cmap),
    ]);
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let mut power = 1u16;
    let mut selector = 0u16;
    while power * 2 <= count {
        power *= 2;
        selector += 1;
    }
    let mut bytes = Vec::new();
    bytes.extend(be32(0x0001_0000));
    bytes.extend(be16(count));
    bytes.extend(be16(power * 16));
    bytes.extend(be16(selector));
    bytes.extend(be16(count * 16 - power * 16));
    let mut offset = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        bytes.extend(tag);
        bytes.extend(be32(0));
        bytes.extend(be32(offset as u32));
        bytes.extend(be32(data.len() as u32));
        body.extend(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + 16 * tables.len() + body.len();
    }
    bytes.extend(body);
    bytes
}

const PNG_RED: RgbaPixel = RgbaPixel {
    red: 250,
    green: 20,
    blue: 30,
    alpha: u8::MAX,
};
const PNG_BLUE: RgbaPixel = RgbaPixel {
    red: 10,
    green: 40,
    blue: 240,
    alpha: u8::MAX,
};

/// A 2x2 PNG: red top row, blue bottom row.
fn tiny_png() -> Vec<u8> {
    hex_toolkit::png::encode_png_rgba(
        PixelDimensions::new(2, 2).unwrap(),
        &[PNG_RED, PNG_RED, PNG_BLUE, PNG_BLUE],
        hex_toolkit::color::RgbProfile::Srgb,
        hex_toolkit::png::PngEncodeOptions::default(),
    )
    .unwrap()
    .into_bytes()
}

fn assert_tiny_bitmap(font: &Font, left: i32, top: i32) {
    let glyph = font.glyph_for_char(EMOJI).unwrap().unwrap();
    assert_eq!(glyph, GlyphId::new(1));
    let Some(ColorGlyph::Bitmap(bitmap)) = font.color_glyph(glyph, 12.0).unwrap() else {
        panic!("a bitmap glyph");
    };
    assert_eq!(bitmap.dimensions, PixelDimensions::new(2, 2).unwrap());
    assert_eq!(bitmap.pixels, vec![PNG_RED, PNG_RED, PNG_BLUE, PNG_BLUE]);
    assert_eq!(bitmap.pixels_per_em, u16::from(SYNTHETIC_PPEM));
    assert_eq!((bitmap.left, bitmap.top), (left, top));
    assert!(
        font.color_glyph(GlyphId::new(2), 12.0).unwrap().is_none(),
        "no data, no bitmap"
    );
    assert!(
        font.glyph_outline(glyph)
            .unwrap()
            .path()
            .commands()
            .is_empty()
    );
}

#[test]
fn synthetic_cbdt_cblc_bitmap_glyphs_decode_with_their_metrics() {
    let png = tiny_png();
    let mut cbdt = Vec::new();
    cbdt.extend(be16(3));
    cbdt.extend(be16(0));
    let record_start = cbdt.len() as u32;
    // Format 17: small metrics (height 2, width 2, bearing x 1, bearing y 2, advance 3).
    cbdt.extend([2u8, 2, 1, 2, 3]);
    cbdt.extend(be32(png.len() as u32));
    cbdt.extend(&png);
    let record_end = cbdt.len() as u32;
    let mut cblc = Vec::new();
    cblc.extend(be16(3));
    cblc.extend(be16(0));
    cblc.extend(be32(1));
    let array = 8 + 48;
    let mut size = vec![0u8; 48];
    size[0..4].copy_from_slice(&be32(array));
    size[8..12].copy_from_slice(&be32(1));
    size[40..42].copy_from_slice(&be16(1));
    size[42..44].copy_from_slice(&be16(1));
    size[44] = SYNTHETIC_PPEM;
    size[45] = SYNTHETIC_PPEM;
    size[46] = 32;
    cblc.extend(size);
    cblc.extend(be16(1));
    cblc.extend(be16(1));
    cblc.extend(be32(8));
    cblc.extend(be16(1));
    cblc.extend(be16(17));
    cblc.extend(be32(0));
    cblc.extend(be32(record_start));
    cblc.extend(be32(record_end));
    let font = Font::from_bytes(sfnt(vec![(*b"CBDT", cbdt), (*b"CBLC", cblc)]).into()).unwrap();
    let formats = font.color_formats();
    assert!(formats.cbdt && !formats.sbix && !formats.colr);
    assert_tiny_bitmap(&font, 1, 2);
}

#[test]
fn synthetic_sbix_bitmap_glyphs_decode_and_follow_dupes() {
    let png = tiny_png();
    let mut strike = Vec::new();
    strike.extend(be16(u16::from(SYNTHETIC_PPEM)));
    strike.extend(be16(72));
    let offsets = 4 + 4 * (usize::from(SYNTHETIC_GLYPHS) + 1);
    let mut glyph_one = Vec::new();
    glyph_one.extend(1i16.to_be_bytes());
    glyph_one.extend((-1i16).to_be_bytes());
    glyph_one.extend(b"png ");
    glyph_one.extend(&png);
    let mut glyph_three = Vec::new();
    glyph_three.extend(0i16.to_be_bytes());
    glyph_three.extend(0i16.to_be_bytes());
    glyph_three.extend(b"dupe");
    glyph_three.extend(be16(1));
    let starts = [
        offsets,
        offsets,
        offsets + glyph_one.len(),
        offsets + glyph_one.len(),
        offsets + glyph_one.len() + glyph_three.len(),
    ];
    for start in starts {
        strike.extend(be32(start as u32));
    }
    strike.extend(glyph_one);
    strike.extend(glyph_three);
    let mut sbix = Vec::new();
    sbix.extend(be16(1));
    sbix.extend(be16(1));
    sbix.extend(be32(1));
    sbix.extend(be32(12));
    sbix.extend(strike);
    let font = Font::from_bytes(sfnt(vec![(*b"sbix", sbix)]).into()).unwrap();
    assert!(font.color_formats().sbix);
    // The origin offset puts the bottom-left corner at (1, -1): its top is 2 - 1 = 1.
    assert_tiny_bitmap(&font, 1, 1);
    let Some(ColorGlyph::Bitmap(duplicate)) = font.color_glyph(GlyphId::new(3), 12.0).unwrap()
    else {
        panic!("a dupe record draws its target");
    };
    assert_eq!(duplicate.pixels, vec![PNG_RED, PNG_RED, PNG_BLUE, PNG_BLUE]);
}

/// A simple TrueType square glyph from (low, low) to (high, high).
fn square_glyph(low: i16, high: i16) -> Vec<u8> {
    let mut glyph = Vec::new();
    glyph.extend(1i16.to_be_bytes());
    for value in [low, low, high, high] {
        glyph.extend(value.to_be_bytes());
    }
    glyph.extend(be16(3));
    glyph.extend(be16(0));
    glyph.extend([1u8; 4]);
    for delta in [low, high - low, 0, low - high] {
        glyph.extend(delta.to_be_bytes());
    }
    for delta in [low, 0, high - low, 0] {
        glyph.extend(delta.to_be_bytes());
    }
    glyph
}

#[test]
fn synthetic_colr_layers_take_cpal_colors_and_the_text_color() {
    let glyphs = [
        Vec::new(),
        Vec::new(),
        square_glyph(0, 800),
        square_glyph(200, 600),
    ];
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for glyph in &glyphs {
        loca.extend(be16((glyf.len() / 2) as u16));
        glyf.extend(glyph);
        if glyf.len() % 2 != 0 {
            glyf.push(0);
        }
    }
    loca.extend(be16((glyf.len() / 2) as u16));
    let mut colr = Vec::new();
    colr.extend(be16(0));
    colr.extend(be16(1));
    colr.extend(be32(14));
    colr.extend(be32(20));
    colr.extend(be16(2));
    colr.extend(be16(1));
    colr.extend(be16(0));
    colr.extend(be16(2));
    colr.extend(be16(2));
    colr.extend(be16(0));
    colr.extend(be16(3));
    colr.extend(be16(0xFFFF));
    let mut cpal = Vec::new();
    cpal.extend(be16(0));
    cpal.extend(be16(1));
    cpal.extend(be16(1));
    cpal.extend(be16(1));
    cpal.extend(be32(14));
    cpal.extend(be16(0));
    cpal.extend([30u8, 20, 250, 255]);
    let font = Font::from_bytes(
        sfnt(vec![
            (*b"glyf", glyf),
            (*b"loca", loca),
            (*b"COLR", colr),
            (*b"CPAL", cpal),
        ])
        .into(),
    )
    .unwrap();
    assert!(font.color_formats().colr);
    let glyph = font.glyph_for_char(EMOJI).unwrap().unwrap();
    let Some(ColorGlyph::Layers(layers)) = font.color_glyph(glyph, 12.0).unwrap() else {
        panic!("COLR layers");
    };
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].glyph, GlyphId::new(2));
    assert_eq!(
        layers[0].color,
        Some(PNG_RED),
        "CPAL stores blue, green, red, alpha"
    );
    assert_eq!(layers[1].glyph, GlyphId::new(3));
    assert_eq!(
        layers[1].color, None,
        "palette index 0xFFFF is the text colour"
    );
    assert!(font.color_glyph(GlyphId::new(2), 12.0).unwrap().is_none());

    // Shaped and filled, the layers keep their colours: red below, the text colour above.
    use hex_toolkit::text_run::{ShapedTextRun, ShapedTextRunOptions, TextShapingConfig};
    let font = Arc::new(font);
    let origin = hex_toolkit::vector_path::PathPoint::new(0.0, 20.0).unwrap();
    let options = ShapedTextRunOptions::new(origin, 20.0, TextShapeDirection::LeftToRight);
    let run = ShapedTextRun::from_text(
        font,
        &EMOJI.to_string(),
        options,
        &TextShapingConfig::new(*b"Latn"),
    )
    .unwrap();
    let text_color = hex_toolkit::color::ProfiledColor::new(
        [0.0, 0.5, 0.0],
        1.0,
        hex_toolkit::color::RgbProfile::Srgb,
    )
    .unwrap();
    let fills = run
        .vector_fills(
            hex_toolkit::vector_path::FlattenOptions::default(),
            text_color,
        )
        .unwrap();
    assert_eq!(fills.len(), 2, "one fill per layer");
    assert_ne!(fills[0].color, text_color, "the palette layer");
    assert_eq!(fills[1].color, text_color, "the foreground layer");
}

// ---- fontconfig configuration ----

fn config_folder(name: &str) -> PathBuf {
    let folder = Path::new(WORK_FOLDER).join("fontconfig").join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("conf.d")).unwrap();
    folder
}

const MAIN_CONFIG: &str = r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<!-- a synthetic configuration -->
<fontconfig>
  <dir>/synthetic/fonts</dir>
  <dir prefix="xdg">fonts</dir>
  <dir>~/.fonts</dir>
  <match target="pattern">
    <test qual="any" name="family"><string>sans</string></test>
    <edit name="family" mode="assign" binding="same"><string>sans-serif</string></edit>
  </match>
  <include ignore_missing="yes">conf.d</include>
  <include ignore_missing="yes">missing.conf</include>
  <selectfont>
    <rejectfont>
      <glob>*.dpkg-tmp</glob>
      <pattern><patelt name="family"><string>Rejected Sans</string></patelt></pattern>
    </rejectfont>
    <acceptfont><glob>/keep/*</glob></acceptfont>
  </selectfont>
</fontconfig>
"#;

const LATIN_CONFIG: &str = r#"<?xml version="1.0"?>
<fontconfig>
  <alias><family>sans-serif</family><prefer><family>First Sans</family></prefer></alias>
  <alias><family>sans-serif</family><prefer><family>Second Sans</family><family>Third Sans</family></prefer>
    <accept><family>Accepted Sans</family></accept><default><family>Last Resort</family></default></alias>
  <match>
    <test qual="all" name="family" compare="not_eq"><string>sans-serif</string></test>
    <test qual="all" name="family" compare="not_eq"><string>serif</string></test>
    <edit name="family" mode="append_last"><string>sans-serif</string></edit>
  </match>
  <match>
    <test name="lang"><string>und-zsye</string></test>
    <test qual="all" name="family" compare="not_eq"><string>emoji</string></test>
    <edit name="family" mode="append" binding="strong"><string>emoji</string></edit>
  </match>
  <alias binding="same"><family>emoji</family><prefer><family>Color Emoji &amp; Co</family></prefer></alias>
  <match><test name="color"><bool>true</bool></test><edit name="family" mode="assign"><string>Never</string></edit></match>
  <match target="font"><edit name="family" mode="assign"><string>Never</string></edit></match>
</fontconfig>
"#;

#[test]
fn fontconfig_files_parse_includes_aliases_matches_and_selections() {
    let folder = config_folder("parse");
    let main = folder.join("fonts.conf");
    std::fs::write(&main, MAIN_CONFIG).unwrap();
    std::fs::write(folder.join("conf.d/60-latin.conf"), LATIN_CONFIG).unwrap();
    std::fs::write(folder.join("conf.d/70-broken.conf"), "<fontconfig><alias>").unwrap();
    std::fs::write(folder.join("conf.d/README"), "not a configuration").unwrap();
    let config = FontConfig::load(&main).expect("the main file loads");
    assert_eq!(
        config.files(),
        &[main.clone(), folder.join("conf.d/60-latin.conf")][..],
        "conf.d files load in order; broken, missing and non-.conf files are skipped"
    );
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    assert_eq!(
        config.directories(),
        &[
            PathBuf::from("/synthetic/fonts"),
            data_home.join("fonts"),
            home.join(".fonts")
        ][..]
    );

    let pattern = config.substitute(FontPattern::new(&["Sans"], "en"));
    let names: Vec<(&str, FontBinding)> = pattern
        .families
        .iter()
        .map(|family| (family.name.as_str(), family.binding))
        .collect();
    assert_eq!(
        names,
        vec![
            ("First Sans", FontBinding::Weak),
            ("Second Sans", FontBinding::Weak),
            ("Third Sans", FontBinding::Weak),
            ("sans-serif", FontBinding::Strong),
            ("Accepted Sans", FontBinding::Weak),
            ("Last Resort", FontBinding::Weak),
        ],
        "earlier prefer lists stay first; sans assigns sans-serif with its own binding"
    );
    // An unknown family gains sans-serif at the end; the earlier aliases do not apply to it, as
    // rules run in document order.
    let pattern = config.substitute(FontPattern::new(&["Unknown Face"], "en"));
    assert_eq!(pattern.families[0].name, "Unknown Face");
    assert_eq!(pattern.families.last().unwrap().name, "sans-serif");
    assert_eq!(pattern.families.len(), 2);
    assert!(pattern.families.iter().all(|family| family.name != "Never"));
    // The emoji language appends emoji strongly and its alias takes the same binding.
    let pattern = config.substitute(FontPattern::new(&["Sans"], "und-zsye"));
    let emoji: Vec<_> = pattern
        .families
        .iter()
        .filter(|family| family.binding == FontBinding::Strong)
        .map(|family| family.name.as_str())
        .collect();
    // An all-qualified test marks the first value, so append puts emoji after First Sans and
    // the emoji alias prepends its preference there (fccfg.c FcConfigMatchValueList).
    assert_eq!(emoji, vec!["Color Emoji & Co", "emoji", "sans-serif"]);
    assert_eq!(pattern.families[1].name, "Color Emoji & Co");

    assert!(config.rejects(Path::new("/fonts/a.ttf.dpkg-tmp"), &[]));
    assert!(config.rejects(Path::new("/fonts/r.ttf"), &["Rejected Sans".to_owned()]));
    assert!(!config.rejects(Path::new("/keep/r.ttf"), &["Rejected Sans".to_owned()]));
    assert!(!config.rejects(Path::new("/fonts/a.ttf"), &["First Sans".to_owned()]));
    assert!(FontConfig::load(&folder.join("absent.conf")).is_none());
    std::fs::write(folder.join("not-fontconfig.conf"), "<html></html>").unwrap();
    assert!(FontConfig::load(&folder.join("not-fontconfig.conf")).is_none());
}

#[test]
fn fontconfig_parsing_is_bounded_on_include_cycles_and_deep_nesting() {
    let folder = config_folder("bounded");
    let main = folder.join("fonts.conf");
    std::fs::write(
        &main,
        "<fontconfig><include>fonts.conf</include><include>conf.d</include></fontconfig>",
    )
    .unwrap();
    std::fs::write(
        folder.join("conf.d/10-loop.conf"),
        "<fontconfig><include>..</include></fontconfig>",
    )
    .unwrap();
    let deep = "<a>".repeat(200) + &"</a>".repeat(200);
    std::fs::write(
        folder.join("conf.d/20-deep.conf"),
        format!("<fontconfig>{deep}</fontconfig>"),
    )
    .unwrap();
    let config = FontConfig::load(&main).expect("a cycle still loads");
    assert_eq!(
        config.files(),
        &[main.clone(), folder.join("conf.d/10-loop.conf")][..],
        "each file loads once; the too deep document is skipped"
    );
}

#[test]
fn installed_fonts_follow_the_system_configuration_for_generics_and_emoji() {
    on_scenario_stack(|| {
        let Some(config) = FontConfig::system() else {
            eprintln!("no readable fontconfig configuration: built-in lists apply");
            return;
        };
        assert!(!config.files().is_empty());
        let index = hex_toolkit::system_fonts::SystemFontIndex::installed();
        let family_of = |face: &hex_toolkit::font_chooser::FontFace| {
            let records = face.font().name_records().unwrap();
            records
                .iter()
                .find(|record| record.name_id == hex_toolkit::font::FONT_NAME_ID_FAMILY)
                .and_then(|record| record.text.clone())
                .unwrap()
        };
        // FcFontMatch of sans-serif under the same configuration, when fc-match exists.
        let expected = std::process::Command::new("fc-match")
            .args(["-f", "%{family[0]}", "sans-serif"])
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
        let face = index
            .resolve(&TextFontDescription {
                family: Some("sans-serif".to_owned()),
                ..TextFontDescription::default()
            })
            .expect("sans-serif resolves");
        if let Some(expected) = expected.filter(|name| !name.is_empty()) {
            assert_eq!(
                family_of(&face),
                expected,
                "the generic family is fc-match's"
            );
        }
        // An emoji-presentation character sorts with und-zsye: a colour font draws it even
        // where the primary covers it, when one is installed.
        if installed_color_font().is_some() {
            let font = index
                .emoji_font(&face.font(), EMOJI)
                .expect("an emoji font");
            assert!(font.color_formats() != Default::default());
        }
    });
}

// ---- XSETTINGS ----

/// The settings this test's manager serves, in XSETTINGS order.
enum ManagerValue {
    Integer(i32),
    Text(&'static str),
}

const XSETTINGS_INTEGER: u8 = 0;
const XSETTINGS_STRING: u8 = 1;
const XSETTINGS_LITTLE_ENDIAN: u8 = 0;
const XFT_DPI_UNITS: i32 = 1024;
const FIRST_DPI: i32 = 120;
const SECOND_DPI: i32 = 144;
const FIRST_FONT: &str = "Serif 13";
const SECOND_FONT: &str = "Monospace 15";
const DEFAULT_FONT: &str = "Sans 10";

fn pad4(bytes: &mut Vec<u8>) {
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
}

/// The _XSETTINGS_SETTINGS property (freedesktop XSETTINGS 0.5), little-endian.
fn xsettings_bytes(serial: u32, settings: &[(&str, ManagerValue)]) -> Vec<u8> {
    let mut bytes = vec![XSETTINGS_LITTLE_ENDIAN, 0, 0, 0];
    bytes.extend(serial.to_le_bytes());
    bytes.extend((settings.len() as u32).to_le_bytes());
    for (name, value) in settings {
        let kind = match value {
            ManagerValue::Integer(_) => XSETTINGS_INTEGER,
            ManagerValue::Text(_) => XSETTINGS_STRING,
        };
        bytes.extend([kind, 0]);
        bytes.extend((name.len() as u16).to_le_bytes());
        bytes.extend(name.as_bytes());
        pad4(&mut bytes);
        bytes.extend(serial.to_le_bytes());
        match value {
            ManagerValue::Integer(value) => bytes.extend(value.to_le_bytes()),
            ManagerValue::Text(text) => {
                bytes.extend((text.len() as u32).to_le_bytes());
                bytes.extend(text.as_bytes());
                pad4(&mut bytes);
            }
        }
    }
    bytes
}

fn manager_settings(font: &'static str, dpi: i32) -> Vec<(&'static str, ManagerValue)> {
    vec![
        ("Gtk/FontName", ManagerValue::Text(font)),
        ("Xft/DPI", ManagerValue::Integer(dpi * XFT_DPI_UNITS)),
        ("Xft/Antialias", ManagerValue::Integer(1)),
        ("Xft/Hinting", ManagerValue::Integer(1)),
        ("Xft/HintStyle", ManagerValue::Text("hintfull")),
        ("Xft/RGBA", ManagerValue::Text("rgb")),
        ("Net/ThemeName", ManagerValue::Text("Adwaita")),
    ]
}

/// A settings manager on its own X connection: it owns _XSETTINGS_S0 with a window carrying
/// _XSETTINGS_SETTINGS, as gnome-settings-daemon or xsettingsd do.
struct SettingsManager {
    connection: hex_toolkit::x11::X11Connection,
    window: hex_toolkit::x11::X11Window,
    selection: hex_toolkit::x11::X11Atom,
    property: hex_toolkit::x11::X11Atom,
}

impl SettingsManager {
    fn start(settings: &[(&str, ManagerValue)]) -> Self {
        use hex_toolkit::x11::{X11AtomName, X11Connection, X11Display, X11EventMask};
        let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
        let address = X11Display::parse(&name).expect("display name parses");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let mut connection =
            X11Connection::connect(address, cookie.as_ref(), crate::fixture::NATIVE_TIMEOUT)
                .expect("the manager connects");
        let atom = |connection: &mut X11Connection, name: &str| {
            connection
                .intern_atom(&X11AtomName::new(name.as_bytes().to_vec()).unwrap(), false)
                .unwrap()
                .unwrap()
        };
        let selection = atom(&mut connection, "_XSETTINGS_S0");
        let property = atom(&mut connection, "_XSETTINGS_SETTINGS");
        let geometry = hex_toolkit::x11::X11WindowGeometry {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        let (window, _) = connection
            .create_window(geometry, X11EventMask::from_bits(0).unwrap())
            .expect("the manager window");
        let mut manager = Self {
            connection,
            window,
            selection,
            property,
        };
        manager.publish(1, settings);
        manager
            .connection
            .set_selection_owner(selection, Some(window), 0)
            .unwrap();
        manager.connection.synchronize().unwrap();
        manager
    }

    fn publish(&mut self, serial: u32, settings: &[(&str, ManagerValue)]) {
        let data = hex_toolkit::x11::X11PropertyData::from_bytes(xsettings_bytes(serial, settings))
            .unwrap();
        self.connection
            .change_property(self.window, self.property, self.property, &data)
            .unwrap();
        self.connection.synchronize().unwrap();
    }

    /// The manager exits: its window goes and the selection loses its owner.
    fn stop(mut self) {
        self.connection
            .set_selection_owner(self.selection, None, 0)
            .unwrap();
        self.connection.destroy_window(self.window).unwrap();
        self.connection.synchronize().unwrap();
    }
}

fn text_setting(settings: &hex_toolkit::settings::Settings, name: &str) -> Option<String> {
    match settings.get(name).unwrap() {
        hex_toolkit::settings::SettingValue::Text(text) => text,
        other => panic!("{name} is text, not {other:?}"),
    }
}

fn integer_setting(settings: &hex_toolkit::settings::Settings, name: &str) -> i64 {
    match settings.get(name).unwrap() {
        hex_toolkit::settings::SettingValue::Integer(value) => value,
        other => panic!("{name} is an integer, not {other:?}"),
    }
}

#[test]
fn xsettings_are_read_watched_and_notified_under_xvfb() {
    on_scenario_stack(|| {
        use crate::fixture::{open_runtime_display, pump_until};
        let manager = SettingsManager::start(&manager_settings(FIRST_FONT, FIRST_DPI));
        let (runtime, init) = open_runtime_display("verify_deep_gap_text");
        let context = runtime.context();
        let settings = init.settings_get_default().expect("default settings");
        let display = runtime
            .display_manager()
            .get_default_display()
            .expect("the default display");
        assert!(
            pump_until(&context, || text_setting(&settings, "gtk-font-name")
                .as_deref()
                == Some(FIRST_FONT)),
            "gtk_init reads Gtk/FontName"
        );
        assert_eq!(
            integer_setting(&settings, "gtk-xft-dpi"),
            i64::from(FIRST_DPI * XFT_DPI_UNITS)
        );
        assert_eq!(integer_setting(&settings, "gtk-xft-antialias"), 1);
        assert_eq!(integer_setting(&settings, "gtk-xft-hinting"), 1);
        assert_eq!(
            text_setting(&settings, "gtk-xft-hintstyle").as_deref(),
            Some("hintfull")
        );
        assert_eq!(
            text_setting(&settings, "gtk-xft-rgba").as_deref(),
            Some("rgb")
        );
        assert_eq!(
            text_setting(&settings, "gtk-theme-name").as_deref(),
            Some("Adwaita")
        );
        let screen = display.get_default_screen();
        assert!(
            pump_until(&context, || (screen.get_resolution()
                - f64::from(FIRST_DPI))
            .abs()
                < 1e-9),
            "Xft/DPI sets the screen resolution as GDK X11 does: {}",
            screen.get_resolution()
        );

        // The default font follows Gtk/FontName for widgets of the display.
        let window =
            hex_toolkit::window::Window::with_environment(&runtime.window_environment()).unwrap();
        let label = hex_toolkit::widget::Label::new("x");
        window
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(
            pump_until(&context, || window.widget().get_mapped()),
            "the window maps"
        );
        let font_of = || {
            let style = label.widget().get_style_context().unwrap();
            style.get_font(style.get_state()).unwrap().expect("a font")
        };
        assert_eq!(font_of().family.as_deref(), Some("Serif"));
        assert_eq!(font_of().size, 13 * TEXT_FONT_SCALE);

        // A changed property notifies exactly the changed settings.
        let notified = Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorder = notified.clone();
        let handler = settings.connect_changed(move |change| {
            recorder.borrow_mut().push(change.name.clone());
        });
        let mut manager = manager;
        manager.publish(2, &manager_settings(SECOND_FONT, SECOND_DPI));
        assert!(
            pump_until(&context, || text_setting(&settings, "gtk-font-name")
                .as_deref()
                == Some(SECOND_FONT)),
            "the PropertyNotify re-reads the settings"
        );
        assert!(pump_until(&context, || integer_setting(
            &settings,
            "gtk-xft-dpi"
        ) == i64::from(
            SECOND_DPI * XFT_DPI_UNITS
        )));
        let names = notified.borrow().clone();
        assert_eq!(
            names.iter().filter(|name| *name == "gtk-font-name").count(),
            1,
            "{names:?}"
        );
        assert_eq!(
            names.iter().filter(|name| *name == "gtk-xft-dpi").count(),
            1
        );
        assert!(
            !names
                .iter()
                .any(|name| name == "gtk-xft-antialias" || name == "gtk-theme-name"),
            "unchanged settings do not notify: {names:?}"
        );
        assert!(pump_until(&context, || (screen.get_resolution()
            - f64::from(SECOND_DPI))
        .abs()
            < 1e-9));
        assert_eq!(font_of().family.as_deref(), Some("Monospace"));
        assert_eq!(font_of().size, 15 * TEXT_FONT_SCALE);

        // The manager exits: the settings fall back to their defaults and notify.
        notified.borrow_mut().clear();
        manager.stop();
        assert!(
            pump_until(&context, || text_setting(&settings, "gtk-font-name")
                .as_deref()
                == Some(DEFAULT_FONT)),
            "losing the manager drops its values"
        );
        assert!(notified.borrow().iter().any(|name| name == "gtk-font-name"));

        // A new owner is found through the selection owner change.
        let second = SettingsManager::start(&manager_settings(FIRST_FONT, FIRST_DPI));
        assert!(
            pump_until(&context, || text_setting(&settings, "gtk-font-name")
                .as_deref()
                == Some(FIRST_FONT)),
            "a new manager is read"
        );
        settings.disconnect(handler);
        window.widget().destroy();
        second.stop();
    });
}
